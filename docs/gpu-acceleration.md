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
| 1b | Anthem's window shows the guest from the graphics card (QEMU's D-Bus display, dma-bufs, direct scanout) | **Done**, seen working; Anthem PR and anthem-qemu#12 not merged yet |
| 2 | virtio-gpu 3D in AnathemaFB, behind a user client | **Done**, seen working; clean-room reviewed, host-visible mapping leak fixed |
| 3 | Mesa's Venus Vulkan driver in macOS | **Done**, seen working |
| 3b | Vulkan window surfaces (`VK_EXT_metal_surface`, `VK_MVK_macos_surface`, swapchain) | **Done**, seen working (one CPU copy per frame) |
| 3c | lavapipe: Vulkan on the processor, any machine (no virtio-gpu 3D needed) | **Done**, seen working |
| 3d | Vulkan in the system disks (`M27_VULKAN`), set up by Anthem with no manual step | **Done**, seen working |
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
reference count exact); a range that fails is held back. `anvgpu-remap-test` shows the leak before and none after.
That check relaxes no macOS security check.

Zero-copy display (below) relaxes the fix's own rule. A held-back range used to stay held back until reboot. Now it
returns to the free list once the kernel has counted the object's references exactly three times, at least 100 ms
apart. The count is taken from before any task mapped the blob, so a reference kept from an earlier mapping is never
counted as the blob's own. This is a tightening: the earlier count, re-measured at each mapping, did not leak in the
same test either. It may also go to later blobs of the same connection. xnu reports one reference less while
paging is in progress. In xnu's source, everything that holds paging also holds a reference of its own for that time,
and a device pager's object is never a shadow, so the undercount cannot hide a reference that keeps a mapping. The
`hammer` case (faults, msync, copies and wiring on a kept mapping for 8 s) and the `again` case (unmap and map again
after a vm_remap) check this.

**Zero-copy display.** In a macOS window, a Venus swapchain image is copied by the GPU into a host-visible buffer.
That buffer is wrapped as an IOSurface (`IOSurfaceAddress`), so WindowServer composites the buffer itself, with no CPU
copy per frame. This is the default; `MESA_WSI_METAL_ZERO_COPY=0` restores the copy. A full-screen window can go to
the display directly with `MESA_WSI_METAL_SCANOUT=1` (ANVGPU_SCANOUT: console user only, one owner per output, back
to the framebuffer on release, close, destroy, a mode change, or when the desktop changes while the client has not
presented for 500 ms). Direct scanout is on by default only where the host's display is known to show it: the VM's
launcher says so per run (Anthem adds `-fw_cfg name=opt/anthem/scanout,string=1` for its own native window, the loader
turns that into the boot-arg `anfb_scanout=1`, AnathemaFB publishes it as `ANVGPU_PARAM_SCANOUT_SHOWN` and the ioreg
property `AnathemaScanoutShown`, and Mesa's WSI follows it). `MESA_WSI_METAL_SCANOUT=0/1` overrides it either way.
Elsewhere (screen=vnc, other loaders, real hardware) full-screen windows stay on zero copy. Before this rule existed,
direct scanout was off by default. The device takes Venus device-memory blobs (linear
XR24 dma-bufs). QEMU's egl-headless display shows them black, because NVIDIA's EGL cannot sample a linear dma-buf as
a 2D texture. Anthem's own window (`screen=native`: QEMU's D-Bus display, with stage 1's QEMU and window fixes) shows
them, sampled as an external texture with no host copy.

Seen in a 27.3 desktop guest (4 vCPU, NVIDIA card, vktri cube, host loaded), first the copy path, then zero copy:

| | fps | app CPU per frame |
|---|---|---|
| windowed 1280x720, IMMEDIATE | 289 → 534 | 1.83 → 0.67 ms |
| windowed 1280x720, FIFO | 75 → 74 | 2.12 → 1.19 ms |
| full screen 1920x1080, IMMEDIATE | 59 → 44 (direct scanout: 99) | 7.6 → 2.6 ms |
| full screen 1920x1080, FIFO | 61 → 41 (direct scanout: 74) | 6.7 → 3.5 ms |

WindowServer composites on the CPU. While any window animates it uses about 170–200% CPU (2 of the 4 vCPUs), with
the copy path or zero copy and at 75 or 534 fps alike. With direct scanout it uses about 0%.

What reaches the screen is a different matter from the app's frame rate. Measured on Anthem's window: the frames
AnathemaFB sends to the host each second (`anvgpu-stat`), and the frames the window draws. Two runs, host load 28:

| full screen 1920x1080 | app fps | frames to the host per second | Anthem's window draws |
|---|---|---|---|
| copy, IMMEDIATE | 91–113 | 10–25 | about 20–25/s |
| zero copy, IMMEDIATE | 71–91 | 19–20 | about 20–25/s |
| direct scanout, IMMEDIATE | 204–285 | 133–254 | 60/s (the host monitor's rate) |
| copy, FIFO | 56–68 | 0–11 | about 20–25/s |
| zero copy, FIFO | 42–62 | 16–18 | about 20–25/s |
| direct scanout, FIFO | 75 | 50–75 | 60/s |

**Shared sync objects.** A sync object (a 64-bit timeline) can be shared with other connections of any task and any
user: `ANVGPU_SYNC_EXPORT` gives its 128-bit random token, `ANVGPU_SYNC_IMPORT` turns a token into a handle on another
connection (`ANVGPU_PARAM_SYNC_SHARE` = 1 says they exist; no ABI change). It is what a cross-process MTLSharedEvent
(an app and WindowServer) needs. An exported sync never goes back (RESET is refused, SIGNAL only raises it), and its
token dies with its last reference. No 3D context is needed. Security: the token is a full capability. Whoever
holds it can wait on the sync and also raise its value; a wrongly raised value makes a waiter go on too early (wrong
pictures), it exposes no memory. Unknown tokens are refused after a 1 ms delay, and a connection with 64 misses
imports no more. Seen in `anvgpu-test`: round trip, a lower value ignored, reset refused, a waiter on one connection
woken by another, a process running as nobody importing and signalling, the sync outliving its creator, the token
gone after the last close, the miss limit.

**Guest blobs over existing memory.** `ANVGPU_BLOB_FROM_MEMORY` makes a virtio-gpu GUEST blob over pages the
caller already has mapped (an IOSurface's, a buffer), so the host can use them in place (scan them out, import them
into Vulkan) instead of receiving copies. Security: only memory mapped in the caller's own task can be named (the
kernel builds the descriptor over the caller's task and wiring fails for anything else); the task can already read
and write those pages, and the host gets exactly them, which it can reach as guest memory anyway. The pages are wired
read-write, so a copy-on-write page is resolved first and the host never sees a page the task no longer has, and they
stay wired until the device answers RESOURCE_UNREF (or is reset): memory the task frees meanwhile is never reused
under the host. Caps: 64 MiB a blob, 1 GiB wired per connection (with its other guest blobs), a quarter of physical
memory for the whole device. Seen in `anvgpu-test` (4G headless): blobs over a buffer and over an IOSurface's pages,
unaligned, unmapped and read-only memory refused, unmapped or released before the blob is destroyed, the caps,
a connection closed with blobs alive.

**Display pipe: IOSurfaces shown in place.** With display pipes on, the pipe turns a plane-0 IOSurface's own guest
pages (its memory descriptor) into a GUEST blob the first time it is presented, and from then on shows it with
SET_SCANOUT_BLOB and a fenced RESOURCE_FLUSH, nothing copied (the model of Apple's paravirtual IOSurface mapper:
pages wired on first display use, released one second after their last use). The surface on screen stays wired, and
so does the one it replaced until the host has answered the flip's fenced flush; only then is the transaction
complete (isTransactionComplete says no until then, and the pipe signals the transaction interrupt once the answer is
there), so CoreDisplay never draws into a buffer the host may still read. Up to 8 surfaces; one nobody has shown for
a second is let go (RESOURCE_UNREF, then unwired). Only linear, uncompressed 32-bit surfaces of the mode's size are
shown this way. It is on where the host says it can: Anthem's fw_cfg entries `opt/anthem/scanout` and
`opt/anthem/guestblob` (the loader turns them into `anfb_scanout=1` and `anfb_guestblob=1`); `anapipeflip=1/0`
overrides for tests, and `ANVGPU_PARAM_PIPE_FLIPS` says whether it is on. Where the device refuses guest-blob scanouts
(unpatched QEMU's virtio-vga-gl, 0x1200) the pipe copies as before. A host that does not answer a flip within 400 ms
gets no more of them on that boot: the transaction completes, a log line says so, `ANVGPU_PARAM_PIPE_FLIPS` goes to 0
and the pipe copies. The limit runs from the flip itself, because the accelerator family asks for completion again
every few ms. Fence numbers on the device's own timeline (no ring) stay below 2^32 for compatibility. The test
boot argument `anfb_lostfence=1` sends larger flip fence IDs. On an older virtio-vga-gl build this triggered one
400 ms wait followed by copying. The build of anthem-qemu PR #15 answered those fences and kept flipping.

With `anapipelog=1` the pipe samples 64 by 64 pixels per frame. It compares the previous IOSurface with what it
showed in place or copied, and checks the copied framebuffer separately for other writers. A change between
samples can indicate late rendering. Writes between sample points or before the first sample can go undetected.
Host-visible device memory is too slow to sample and is skipped on flips. Every five seconds of activity the
pipe reports per-surface totals. With or without this option, the start-to-completion line times the interval
from entry to `performTransaction` until `isTransactionComplete` returns true, including the host wait for a flip.
It excludes rendering and earlier queuing. The current transaction goes into the completion count of the next
report if it is still pending when the summary runs.

The host imports the surface pages with udmabuf: a 1920x1080 surface is
about 2000 separate pages, above Linux's default `list_limit` of 1024 for udmabuf (`/sys/module/udmabuf/parameters/
list_limit`; QEMU then logs `UDMABUF_CREATE_LIST: Invalid argument` and the scanout is refused). Seen on
virtio-vga-gl (4G headless, list_limit 16384, `pipeprobe` waiting for each frame to complete): 0.7–1.1 ms from begin to
completion against 4.0 ms copied; most flips wait for the host's answer, about 0.7 ms each; idle surfaces let go after a
second. (Figures of 0.07–0.2 ms given earlier came from a `pipeprobe` whose wait did not wait for completion: Wait's
second argument has to be 1. Times measured before 2026-12-17 all have that flaw.)

**WindowServer measurements.** With the Metal compositor (326e204e), display pipes and the QEMU build of
anthem-qemu PR #15, `tools/m27/virtio3d/probes/winmove.m` moved three windows, one translucent, on a 1920×1080
desktop in a 4 GiB guest. We captured the headless D-Bus output with QMP for 130 seconds per run. These are the
last 26 five-second pipe reports per run, weighted by completed transactions, with surface logging off.

| Path | Completions | Mean (ms) | Worst (ms) |
| --- | ---: | ---: | ---: |
| In place | 2374 | 3.18 | 261 |
| Copied (`anapipeflip=0`) | 3176 | 10.07 | 409 |
| In place | 3100 | 2.78 | 96 |
| Copied | 2912 | 10.46 | 76 |

The pipe averaged 2.95 ms in place and 10.26 ms copied. The number of completed frames varied in both directions.
These timings do not measure desktop frame rate, time to physical display or the time the compositor spent drawing.
Across those four runs and a fifth with in-place logging, all 17,916 motion captures showed a picture. Dark frames
occurred during startup. The first logged run reported no late writes across 3,604 presentations.

Two more 50-second runs with logging on gave no late writes in the intact serial reports (1,158 checks in
place, 1,083 copied) and no outside framebuffer writes reported. Some serial lines were interleaved. We saw a
horizontal split in a copied screenshot. To check for similar frames, we took additional QMP dumps for 32 seconds
per run and looked for adjacent rows of 518 solid teal pixels whose left edges differed by two or more pixels.
This found 9 of 799 dumps on the copy path and 0 of 391 in place. It misses splits elsewhere. A screenshot taken
during a framebuffer update could show a partial frame. We did not test a visible viewer.

**Display pipe: zero copy.** With display pipes on (`anametal` and `anaiop`), a plane-0 IOSurface whose pixels are a
virtio-gpu blob is scanned out as that blob (SET_SCANOUT_BLOB), with no copy: either a surface made over a blob's
mapping in the host-visible region (found by where its pages are), or a surface bound to a blob with
`ANVGPU_SURFACE_BIND` (by the address of the caller's own mapping of the blob). Everything else is copied into the
framebuffer as before; a blob that cannot be scanned out is not copied either (the processor reads the host-visible
region at a few MB/s). Flips follow `ANVGPU_PARAM_SCANOUT_SHOWN` (only where the host's display shows blobs);
boot-arg `anapipeflip=1/0` overrides. Security of `ANVGPU_SURFACE_BIND`: only a task with the display owner's
entitlement (`com.apple.private.hid.client.event-monitor`, which the accelerator family already asks of a display
pipe's owner: WindowServer) may bind. That task already decides what the screen shows; no other task can put a blob
under a surface, and a task can only name memory it has mapped itself. Whether the caller holds the IOSurface
cannot be checked from the kernel with public interfaces; instead the first transaction that uses a binding pins
that IOSurface object, so a reused surface id is never shown from an old binding. One binding per surface, 64 per
connection, 256 in all; a binding ends with UNBIND, the blob's destruction or its connection's close. Seen with
`pipeprobe` (4G headless): blob surfaces 0.7–0.8 ms per transaction against 7.8 ms copied (not times to completion, see above);
binding without the entitlement refused.

**Hardware cursor.** AnathemaFB puts the pointer on virtio-gpu's cursor plane (the cursor queue, a 64x64 ARGB
resource, VIRTIO 1.2 5.7.6.6 and 5.7.6.10), so WindowServer no longer draws it into the framebuffer. IOFramebuffer
hands over the image and the moves while it holds a spin lock. So the image is staged there, and a thread call uploads
it and points the cursor at it. Moves are queued without waiting. `anfb` bit 4 keeps the software cursor, and dmesg
says which cursor is used. Seen on Anthem's native window (host load 33-50), with the pointer going round a circle at
60 Hz (QMP absolute events):

| | WindowServer CPU, idle | moving | frames to the host while moving |
|---|---|---|---|
| hardware cursor | 21% | 35% | 0.1/s (the pointer never touches the framebuffer) |
| software cursor | 26% | 65% | 1.6/s (the pointer reached the screen 1.6 times a second) |

Anthem's window gets each pointer picture once, with the hot spot AppKit reports: arrow 5,5, I-beam 12,11, crosshair
11,11, pointing hand 12,8, resize 15,12 and 12,14, closed hand 15,16. The pointer also shows over a direct-scanout
full-screen app (seen by stage 1). Details found black-box:
- QEMU's display reads resource 0 in MOVE_CURSOR as "hidden", although the spec says the field is ignored. Moves
  carry the resource and hot spot.
- IOFramebuffer goes round up to 30 cursor frames holding the same picture, and hides and shows the cursor around each
  switch. An identical picture is not uploaded again, and a hide undone within 30 ms never reaches the device.
  Before that, the I-beam was defined about 100 times in a few seconds; now once.
- IOFramebuffer is told the plane takes cursors up to 256x256. When it gets a refusal for size, it drew nothing at all
  here. A larger image (Retina, an enlarged pointer) keeps its size and is cut to the 64x64 around its hot spot (a 96x96
  test cursor arrived with hot spot 8,8). Any other refusal hides the plane.

Not yet checked:
- With the hardware cursor, QEMU's screendump and VNC grabs have no pointer. VNC viewers need the cursor
  pseudo-encoding (stage 1 is adding it to Anthem's VNC server; QEMU's own is untested here).
- Retina mode itself is untested.

A composited window does worse still. A 1280x720 vktri at 72–75 app fps reaches the host 0–5 times a second, and the
window shows 2–5 frames a second. WindowServer's software compositing sets that rate, not the app or the copy.

## Stage 3: Vulkan in macOS

Mesa 26.3.1's Venus driver gets a backend for the user client (`vn_renderer_anathema.c`, MIT) and a 59-line patch;
`build-vulkan.sh` (then called `build-venus.sh`) cross-builds Mesa, the Khronos loader and `vulkaninfo` on Linux from pinned, checksummed sources in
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
see the timer note below). IMMEDIATE presents as fast as frames come. Venus presents synchronously on macOS: its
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

**Timer note (corrected):** sleeps of a few milliseconds or more came back 3–5 times late in these runs (`usleep(16 ms)`:
79 ms). The cause was not the guest's timers but how the tests were started: over adb, whose launchd plist lacked
`ProcessType`, so everything it started (`launchctl asuser` too) ran clamped at utility priority with coalesced timers
(fixed on `agent/guest-timers`). CVDisplayLink kept exact time either way. **The stage 3 and 3b numbers above come from
such clamped runs**: Venus' GPU-bound numbers matched the host, so they hardly moved; the frame rates of window
presents may be somewhat higher unclamped. Stage 3c's numbers were taken unclamped.

**Fewer copies, later.** The CPU copy (step 3) goes away if Venus can blit straight into the IOSurface's pages. That
needs two things: the kernel making a guest blob from a task's own pages (an IOSurface), and Venus importing it
(`VK_EXT_external_memory_host`). Another route avoids step 4: a blob the host scans out directly, through WindowServer
compositing on the GPU (stage 5).

## Stage 3c: lavapipe, Vulkan on the processor

Mesa's lavapipe (Vulkan on llvmpipe's JIT, MIT) with a static LLVM 23.1.5 (only the libraries Mesa needs, ~7 minutes
to build), in the same package as Venus: one Mesa build with both drivers (`build-vulkan.sh`, `DRIVERS="venus
lavapipe"`), sharing the window surfaces of stage 3b. The LLVM steps and one Mesa patch (export only the ICD's entry
points on darwin) come from the Metal layer's build: there is one lavapipe build for both.

Both drivers' manifests are installed, and the loader offers whichever finds its device: in a VM without virtio-gpu 3D
Venus finds no `AnathemaVirtGPU` and is skipped quietly, leaving `llvmpipe (LLVM 23.1.5, 256 bits)`. With both, the
macOS loader lists them in no particular order (it sorts drivers on Linux only), and the CPU came first. Mesa's
device-select layer (an implicit layer, with a 4-line patch: no libdrm on macOS) puts the GPU first. To choose:
`VK_DRIVER_FILES=/Library/Anathema/Vulkan/icd.d/anathema_lvp_icd.x86_64.json` (or `_venus_`) gives one driver only,
`MESA_VK_DEVICE_SELECT=10005:0` puts lavapipe first, `NODEVICE_SELECT=1` turns the layer off.

Seen in a macOS 27.3 VM with `gpu=std` (2 vCPUs, desktop, host busy at load 16–28):

| | Host lavapipe (20 threads) | Linux guest lavapipe (4 vCPUs) | macOS guest lavapipe (2 vCPUs) |
|---|---|---|---|
| Render checksum (1024×768) | 3d86f6857c6093e8 | 3d86f6857c6093e8 | **3d86f6857c6093e8** |
| SAXPY 16M floats, incl. submit | 14–22 ms | 107 ms | 39–65 ms, exact |
| FMA (GFLOPS) | 118–139 | 33–36 | 3.6 |
| Render, one submit per frame (fps) | 233 | 64 | 26 |
| vktri, 640×480 window, IMMEDIATE (fps) | | | 1,207 |

The FIFO rate follows the display: 30 Hz on the firmware framebuffer of `gpu=std` (CVDisplayLink says so), so 30 fps
in each of two windows. The FMA rate is low for two cores and not looked into yet.

**The JIT and code signing.** llvmpipe maps its code writable, then executable (LLVM's SectionMemoryManager), without
`MAP_JIT`. On macOS that is allowed for any process without the hardened runtime; a hardened app needs
`com.apple.security.cs.allow-unsigned-executable-memory` (`allow-jit` covers only `MAP_JIT` pages). In these guests it
ran in all four cases tried (ad hoc signed, hardened runtime with no entitlement, with `allow-jit`, with
`allow-unsigned-executable-memory`): Anathema's kernel collection carries Apple's AMFI without its code (`--codeless`),
and AMFI is what enforces those rules. That is how Anathema is today, not something this work relaxed; on a system
with AMFI, a hardened app without that entitlement would fail to run lavapipe's shaders.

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
the screendump patch.

**The window** (Anthem branch `agent/native-display`, with destinal/anthem-qemu#12): `screen=native`, the default,
puts every machine on QEMU's D-Bus display. With `gpu=virtio-3d` (`gl=on`) the window imports the guest's scanout
as a dma-buf and draws it as a texture, with no copy through the processor; the guest's own full-screen buffers
(direct scanout) are drawn as external textures, since NVIDIA cannot read a linear dma-buf as a 2D one. The run then
serves the VNC sockets itself, and Anthem's QEMU passes `opt/anthem/scanout=1` in fw_cfg so that the guest knows the
host shows direct scanout. `gpu=std` and `gpu=virtio` use the display without GL, with QEMU's VNC beside it.
Measured: a full-screen vktri at 73-77 fps reaches the window as 52 page flips a second, drawn at 0.2 ms each;
over egl-headless and VNC the same run drew 6 frames a second and held the guest to 7. Details in Anthem's
`docs/gpu-3d.md` ("The screen").

**Vulkan with no manual step** (Anthem branch `agent/vulkan-in-image`, Anathema `agent/virtio-gpu-3d`):

- Anathema's step 92 (the VM images) takes `M27_VULKAN=venus|lavapipe|all`: it builds the package with
  `build-vulkan.sh` (or takes `VULKAN_PKG`) and puts it in every image, root-owned, under `/Library/Anathema/Vulkan`
  and `/usr/local/{lib,share/vulkan}`. Step 70 turns on AnathemaFB (`M27_FB=1`, `anfb=1`) when `M27_VULKAN` has Venus.
- Anthem's `setup` passes `M27_VULKAN=all` to that step where this computer can build both drivers (lavapipe needs
  the host's LLVM to be the version `build-vulkan.sh` pins; otherwise `venus`, or nothing, with a line saying why), and
  a `gpu=virtio-3d` machine's stick gets `M27_VULKAN=venus`. `anthem engine` shows `vulkan` among what a checkout can do.
- System disks made before this have no Vulkan in them: `anthem setup run images` makes them again (machines that are
  overlays of the old disks then need making again too).

Example (seen working with a desktop disk made by step 92 exactly as `setup`'s images step runs it, given to
`anthem create` as `disk=`; the owner's own system disks were not made again, since machines are overlays of them):

    anthem create mymac system=desktop gpu=virtio-3d gpu_vulkan=nvidia
    anthem start mymac        # vulkaninfo, vktest and vktri work in the guest at once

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
