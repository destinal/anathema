# NVK for macOS over AnathemaGPU (work in progress)

Mesa's Vulkan driver for NVIDIA GPUs, with a backend for the `AnathemaGPU` user client (docs/GPU-INTERFACE.md of NVClean) instead of
nouveau's DRM calls. The patch applies to Mesa commit `41b693e`. Builds on Linux for x86_64 macOS.

State: builds; on macOS 27.3 (26C62) in a VM with a mock card it loads, makes an instance and finds no GPU, as it should there.
`test/nvktest` runs Vulkan copies, semaphores and sparse binding through it on NVClean's client code and the model of RM and the GPU.
`work/nvkwork` is the program for the first runs on a card: copies, semaphores, fills, sparse binding, images, a compute shader and a
draw, each read back and checked. It passes on lavapipe; on the model its calls go through, its shaders do not run there.
With `--out DIR` it saves wrong data next to what was expected, and draw's picture as a PNG.
On a GB206 (RTX 5060 Ti, passed through to a 26C62 VM, NVClean 326bdddb99c2) every part of `nvkwork` passed on 2026-12-19, one start
each: small workloads in one program, nothing on a screen, not yet a conformance test or a real application. The picture it drew is
the same as lavapipe's, byte for byte. Without a window, `VK_EXT_headless_surface` gives a
swapchain whose images are presented into ordinary memory (`nvkwork`'s part `swap` checks them; with `MESA_VK_WSI_HEADLESS_DUMP=DIR` the
driver writes each presented image to DIR). That has run on lavapipe and on the model of RM in `test`, not on a card.

Windows: `VK_EXT_metal_surface` without Metal (`src/vulkan/wsi/wsi_iosurface_*`, `wsi_common_iosurface.c`). Pictures are copied into
IOSurfaces (BGRA8, sRGB) and shown on a plain CALayer that the driver puts on the app's CAMetalLayer; FIFO, MAILBOX and IMMEDIATE, public
calls only. A surface is used again only after a newer one was seen in use and WindowServer let go of it. What has run:

- On Linux, with a pretend compositor and lavapipe: every presented pixel checked (`setup-wsi.sh lavapipe`, `wsitest/fakelayer.c`), and the part
  that paces and reuses surfaces alone, also under the thread and address sanitizers (`wsitest/presentertest.c`).
- In a 26C62 VM with QEMU's plain VGA, 2026-12-19: lavapipe for macOS with this window code instead of Mesa's Metal one (`setup-wsi.sh
  lavapipe-mac`). `wsitest/vkwin.m`: FIFO, MAILBOX and IMMEDIATE, 90 sizes in a row, hidden and back, two windows, a window closed while
  pictures go on, a swapchain destroyed on the main thread; pictures of the screen read back by `wsitest/winpix.py`. Two windows
  for 10 minutes with ten changes of size: no stuck picture, no errors, the program's memory stayed between 39 and 45 MB.
  Khronos' vkcube (Vulkan-Tools v1.4.372, through the Vulkan loader; `wsitest/cubemain.m`) draws and follows a new size.
- The conformance tests' cases for this kind of window (`dEQP-VK.wsi.metal`) there: all 4,894 ran, 209 passed, 4,678 are not
  supported (present modes, transforms, scaling and extensions that are not offered), 7 failed. All 7 are one check in `supported_flags`: the suite
  wants the protected flag reported, but protected swapchains are not supported here. No crash, no hang. lavapipe has no `VK_KHR_present_id`, so
  waiting for a present was not tested. The suite's windows are layers that are on no screen.
- What Core Animation does with surfaces that do not come from Metal: `wsitest/layertest.m`.

Minimising a window could not be tested: that image's Dock crashes when any window is minimised, also one without Vulkan. The display link there
runs at 30 Hz, so FIFO does. A hidden window, or a layer in no window, gets about 10 pictures a second with FIFO. NVK itself has not drawn into
a window yet.

For longer runs: `nvkwork`'s parts `big` (buffers from 2 MiB to 1 GiB, 128 at once, a
sparse buffer in 64 KiB pieces), `burn` and `--seconds` (longer work), `pair` (two programs at once) and `fault` (a shader that writes
where nothing is mapped, while a second program draws). NVK binds in 64 KiB steps and reserves 2 MiB and more in whole 2 MiB
pages, because that is what RM does with a range at a fixed address. `big` also needs a fix in NVClean: 326bdddb99c2 cannot map a piece
of a video buffer of 2 MiB or more at an offset that does not match the address. The same goes for one of the 164 cases below,
`resolve_image.whole.8_bit_bind_offset`. A first run on af85736cb815, a build with that fix, stopped after one start on 2026-12-19: NVK's
16 steps passed, the driver's own test of mappings in 4 KiB steps did not.

On a GB206 with NVClean bb897e0a (the same day, one program at a time, nothing on a screen): 163 of the 164 conformance cases listed
below ran: 161 passed, two are not supported because NVClean offers no copy queue. `resolve_image.whole.8_bit_bind_offset` was left out, this
build lacks the fix for it. Copies ran for 9 seconds (24,560 rounds) without a wrong word, until errors on that machine's PCIe link ended the test. `big`,
`burn`, `pair` and `fault` have not finished on a card.

With Metal on it (AnathemaMetal, NVClean 3151ed69ac4c, 2026-12-20, 26C62 VM, nothing on a screen) on the same GB206: mtltest 39 of 39, rttest 43
of 43 (two cases left out). r2test passed 45 of 50 and then stopped, as did the speed test's drawing part: the backend gave NVK the rounded size
of a range of 2 MiB or more, and an image whose size is no multiple of 2 MiB was bound beyond its memory (an assertion; NVClean refuses such a
bind). Fixed here: `test/nvktest` follows every mapping and binds such images, 1920x1080, 2560x1440 and 3840x2160 among them. The fix has run on
the model only, not yet on a card.

Maps in macOS aborted on a GA107 (RTX 3050 Ti Mobile, 26C62 VM, 2026-12-22) at its first depth and stencil texture (D32_SFLOAT_S8_UINT): on
Turing and Ampere the plane for stencil copies has a PTE kind and is bound on its own, but its offset was not a multiple of 64 KiB. Fixed;
Maps draws and searches there now. `test/nvktest` makes such images (`FAMILY=turing` or `ampere`: the model is such a card).

Buffers are copied by a compute shader where a queue has compute. From system memory to the card that made 0.8 GB/s, the other way 3.2
(PCIe 5.0 GT/s x8, a busy PC). `NVK_COPY=ce` takes the copy engine instead, to compare the two; not measured yet.

`cts/` builds part of Khronos' conformance tests (VK-GL-CTS, tag vulkan-cts-1.4.7.2, Apache-2.0, fetched separately) for Linux and
x86_64 macOS without a window system. `cts/lists` has 164 cases with the result expected of each: "not supported" is NVK's own answer on
the model, "pass" is only expected where lavapipe passes the case too. That is a small selection, not a conformance claim.
In a 26C62 guest with a software driver (SwiftShader) in NVK's place the suite runs: 136 of the 164 came out as expected, the other 28 it
does not support. That checks the macOS build of the suite, not NVK.
`test/build-so.sh` makes the model a library to preload, so that other Vulkan programs run on NVK without a card; shaders do not run there.

The scripts are the ones used in the work directory and expect its layout (`env.sh` with tool paths and a Meson cross file for
clang, Apple's SDK and a Rust std for x86_64-apple-darwin, neither of them here). They are a record, not yet a build anyone can run.
