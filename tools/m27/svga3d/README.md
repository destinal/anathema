# Vulkan on VMware's 3D card (SVGA3D), not usable yet

Mesa's Vulkan front (lavapipe's) on Mesa's svga driver. Base: Mesa main 31ffcd5 (27.0-devel, the first with `svga_nir_to_dxbc`), MIT, patches in `mesa/`.
- `0001`: the vmwgfx winsys reaches "the kernel" through one function; on the host that is a recorder (`ANASVGA_RECORD=file`, or live to a model of the card: `ANASVGA_MODEL=socket`), format in FORMAT.md.
- `tests/tri.c`: a triangle through the gallium driver alone. `tests/dump.py`: what a recording holds.
