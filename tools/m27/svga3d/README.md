# Vulkan on VMware's 3D card (SVGA3D), not usable yet

Mesa's Vulkan front (lavapipe's) on Mesa's svga driver. Base: Mesa main 31ffcd5 (27.0-devel, the first with `svga_nir_to_dxbc`), MIT, patches in `mesa/`.
- `0001`: the vmwgfx winsys reaches "the kernel" through one function; on the host that is a recorder (`ANASVGA_RECORD=file`, or live to a model of the card: `ANASVGA_MODEL=socket`), format in FORMAT.md.
- `tests/tri.c`: a triangle through the gallium driver alone. `tests/dump.py`: what a recording holds.
- `tests/vkmix.c`: indexed draws between storing and only-reading dispatches, vertices and tables in one heap. `tests/vkcase.c`: the shaders of r2test's cases tri/g1 and stagein, drawn as they do it and compared with their reference
  picture (`checktri.h`, cut out of r2test.m). Its four `*.spv.h` are not here: translate `metal/fixtures/msl/render.metal` with air2spv (fragment shaders with `--vs`) and write each file's words as a C array of the kernel's name.
- `tests/shaders.py`: shaders out of a recording (then `vkd3d-compiler -x dxbc-tpf -b d3d-asm`). `tests/args.py`: commands with their arguments. `tests/emu.py`: runs a vertex shader's listing on the recorded heap, to tell a wrong shader from a wrong card.
- `build-macos.sh`: the same driver for macOS x86_64 without LLVM; there the winsys talks to AnathemaFB (`ansvga3d=1`, off by default) through `anasvga_iokit.c`. `tests/fwd.py OBJECT` writes the vk* functions a test
  needs, so that it runs without the Vulkan loader (`ANASVGA_DRIVER=libvulkan_lvp.dylib`). `ANASVGA_SYNC=1` waits after every submission, to tell ordering faults from others.
  12-28, macOS 27.3 headless in QEMU on the model of the card, as root: vkcomp, vkquad, vktri, vkcase (tri/g1, stagein) and vkmix pass 10 of 10 each, without a wrong pixel. Not run: real VMware, the Metal layer.
