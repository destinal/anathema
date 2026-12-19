# NVK for macOS over AnathemaGPU (work in progress)

Mesa's Vulkan driver for NVIDIA GPUs, with a backend for the `AnathemaGPU` user client (docs/GPU-INTERFACE.md of NVClean) instead of
nouveau's DRM calls. The patch applies to Mesa commit `41b693e`. Builds on Linux for x86_64 macOS.

State: builds; on macOS 27.3 (26C62) in a VM with a mock card it loads, makes an instance and finds no GPU, as it should there.
`test/nvktest` runs Vulkan copies, semaphores and sparse binding through it on NVClean's client code and the model of RM and the GPU.
`work/nvkwork` is the program for the first runs on a card: copies, semaphores, fills, sparse binding, images, a compute shader and a
draw, each read back and checked. It passes on lavapipe; on the model its calls go through, its shaders do not run there.
With `--out DIR` it saves wrong data next to what was expected, and draw's picture as a PNG.
**It has not run on a card.** No window system support yet.

The scripts are the ones used in the work directory and expect its layout (`env.sh` with tool paths and a Meson cross file for
clang, Apple's SDK and a Rust std for x86_64-apple-darwin, neither of them here). They are a record, not yet a build anyone can run.
