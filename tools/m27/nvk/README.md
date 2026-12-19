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
the same as lavapipe's, byte for byte. No window yet: `VK_EXT_headless_surface` gives a
swapchain whose images are presented into ordinary memory (`nvkwork`'s part `swap` checks them; with `MESA_VK_WSI_HEADLESS_DUMP=DIR` the
driver writes each presented image to DIR). That has run on lavapipe and on the model of RM in `test`, not on a card.

Prepared for a second set of runs, none of it run on a card yet: `nvkwork`'s parts `big` (buffers from 2 MiB to 1 GiB, 128 at once, a
sparse buffer in 64 KiB pieces), `burn` and `--seconds` (longer work), `pair` (two programs at once) and `fault` (a shader that writes
where nothing is mapped, while a second program draws). NVK binds in 64 KiB steps and reserves 2 MiB and more in whole 2 MiB
pages, because that is what RM does with a range at a fixed address. `big` also needs a fix in NVClean: 326bdddb99c2 cannot map a piece
of a video buffer of 2 MiB or more at an offset that does not match the address. The same goes for one of the 164 cases below,
`resolve_image.whole.8_bit_bind_offset`. A first run on af85736cb815, a build with that fix, stopped after one start on 2026-12-19: NVK's
16 steps passed, the driver's own test of mappings in 4 KiB steps did not.

`cts/` builds part of Khronos' conformance tests (VK-GL-CTS, tag vulkan-cts-1.4.7.2, Apache-2.0, fetched separately) for Linux and
x86_64 macOS without a window system. `cts/lists` has 164 cases with the result expected of each: "not supported" is NVK's own answer on
the model, "pass" is only expected where lavapipe passes the case too. That is a small selection, not a conformance claim.
In a 26C62 guest with a software driver (SwiftShader) in NVK's place the suite runs: 136 of the 164 came out as expected, the other 28 it
does not support. That checks the macOS build of the suite, not NVK.
`test/build-so.sh` makes the model a library to preload, so that other Vulkan programs run on NVK without a card; shaders do not run there.

The scripts are the ones used in the work directory and expect its layout (`env.sh` with tool paths and a Meson cross file for
clang, Apple's SDK and a Rust std for x86_64-apple-darwin, neither of them here). They are a record, not yet a build anyone can run.
