# hasvk for macOS over AnathemaGPU

Mesa's Vulkan driver for Intel's Gen7.5 (HD 4600) and Gen8 (HD 6000) on our kernel parts AnathemaHSW and AnathemaBDW: `patches/`, thirty-two commits on Mesa `6ba18df` (Mesa's MIT licence; `git am patches/*`). Each builds for Linux.

| Patches | What | Of use to Mesa itself |
|---|---|---|
| 0001-0004 | bugs on Haswell: writes to 64 and 128-bit storage images lost; `vkCmdDispatch` without groups hung the chip; one sample without attachments; 16-bit float comparisons that Gen7 doesn't have | yes |
| 0005-0006 | bugs in vertex, tessellation and geometry shaders: reading a storage image aborted; a uniform vector across 16 bytes (scalar layout) got the wrong components (seen in the code that is generated: Arch's 26.3.3 reads `.wxzz` for a vec3 at byte 28; the conformance test compares zeros and passes; `vertimage uniform` checks real values) | yes |
| 0007-0008 | `textureGather` of the green channel of R32G32 images returned red (`test/gather`: 1,764 wrong values with Arch's 26.3.3 and with ours before, 0 with them) | yes |
| 0009-0010 | fragment shaders of more than 16,383 instructions were refused, and nobody said why: long branches are split, jumps checked one by one (`elk_test_nir_split_long_ifs.cpp`) | yes |
| 0011 | temporary files when real and effective user differ, as in macOS's WindowServer: no device without it | yes |
| 0012-0013 | full state pools fail with an error; fixed addresses below 2 GiB in place of relocations | perhaps |
| 0014-0016 | buffer device addresses through one raw surface; 8, 16 and 64-bit integers in all stages (our Metal layer needs them) | perhaps |
| 0017-0020 | macOS: device info by PCI ID, syncs without libdrm, the kernel's L3 split, the `AnathemaGPU` user client | no |
| 0021 | `VK_KHR_vertex_attribute_divisor` under its KHR name, which the Metal layer asks for (step rates above 1; r2test 03-T2-14) | yes |
| 0022 | `VK_KHR_dynamic_rendering_local_read`: framebuffer fetch in the Metal layer. Without it the lock screen's clock, the Dock's calendar icon and the widgets' contents were missing | yes |
| 0023 | The stencil shadow follows a global barrier inside a rendering: this chip can't sample stencil itself, and a program that read back the stencil it had just drawn got the old value (9 `local_read` conformance cases) | yes |
| 0024 | Subgroup arithmetic on Gfx7, made of ballots and shuffles; hasvk offered none, and a program for subgroups of 32 hung when two of them went different ways | yes |
| 0025 | Broadwell (HD 6000) from AnathemaBDW, whose driver number is its own. 0025 to 0029: see "Broadwell" | no |
| 0026 | Batches grow on macOS instead of being chained: the kernel wants their length, and runs a checked copy, where a called secondary's jump back (written by the GPU) has address 0 | no |
| 0027 | Broadwell with fixed addresses inside 2 GB, as Haswell | no |
| 0028 | Broadwell without INSTPM: constant buffer 0 relative to the dynamic state | no |
| 0029 | The L3 split AnathemaBDW sets: 24 shared memory, 16 URB, 16 data, 32 read-only | no |
| 0030 | `vkCmdDispatchBase` without groups sends no walker on Gfx8 either; on Haswell nothing changes (0002) | yes |
| 0031 | Waits end with `VK_ERROR_DEVICE_LOST` when the device is lost: a job refused on Mesa's own submit thread left whoever waited for it asleep for ever | yes |
| 0032 | Programs with a window: `VK_EXT_metal_surface`, `VK_MVK_macos_surface` and `VK_KHR_swapchain` (before, `vkCreateInstance` said -7). The frames go into IOSurfaces as with virtio3d's 0002, but in C over the Objective-C runtime, loaded at the first surface: no Apple SDK for the build, nothing new for programs without a window | no |

## State, 2026-12-23: runs in macOS 27.3 on a real HD 4600

In a VM with the chip passed through, as root (the user client is for our tests only: `anhsw=1 anhswclient=1`), AnathemaHSW of ae9af03e with its batch parser. Since then WindowServer draws the desktop with it, too (below).

| | Linux i915 | `standin` | macOS |
|---|---|---|---|
| our 299 compute cases (vkrun) | 296 | 296 | 296, the same three fail |
| texture cases, triangle, `test/fulltest` | all | all | all |
| conformance, `cts/some.txt` (2,204) | 1,375 | 1,359 | 1,359 |
| conformance, `cts/wide.txt` (6,719) | not run again | not run again | 2,917 |
| `test/vkspin`, 100 frames against i915 | | | the same but for one pixel, by 1 of 255 |

The rest of `some` is not supported, but for one case (first gap below); i915 has 16 more because it has file descriptors. `wide`: 3,794 not supported, 1 warning, 7 not passing: 3 abort in Mesa's assertions (first two gaps),
`max_concurrent.device` wants 32 devices and a program gets 16 channels, two fail on i915, too (`create_instance_layer_name_abuse`, `device_memory_budget_multi_instance`), one is fixed since (`instance_extension_dependencies`).
Two conformance runs side by side while a third program was killed 25 times in the middle of drawing: the same results. 362,518 jobs in that boot: no batch refused, no hang, no DMA fault.

Known gaps: views of blocks of compressed 3D images; events set by the CPU while a command buffer waits (hasvk has no event waits on gfx7); NaN in `sign`,
subnormal halves; bit-6 swizzling of tiled memory must be off (AnathemaHSW turns it off) or reported by parameter 0x10b.

The numbers above are from before 0005 to 0011 and 0015. With 0005, 0006 and 0015, **in macOS 27.3 on the chip**: 11,247 of the 11,276 supported cases of a sample of the whole conformance suite pass, three programs side by side,
no lost device, no stopped job (2026-12-23). On Linux's i915 (the chip, 2026-12-23): of 27,413 cases sampled from the whole conformance suite 11,276 are supported and 11,106 of them passed in one run
with three programs side by side. Nine fail alone, too, and the same nine with Arch's hasvk 26.3.3: precision of `sin` (2), border colours with a swizzle (4), random descriptor sets (2), a timestamp (1). Some `max_in_out`
cases of tessellation run out of registers, with Arch's driver as well. `test/vertimage` reads storage images of nine kinds in a vertex shader: all right. In macOS the same nine fail, and no others.

**Open:** side by side on i915, ours has rare lost devices and whole runs of wrong pictures (2 of 3 tries, never alone; Arch's driver 0 of 3). i915 has one address space for all programs on this chip, and 0013 fixes the
addresses, so they probably collide there; not proven. In macOS each program has an address space of its own, and three side by side gave no such fault.

**Desktop** (2026-12-23, test VM with the chip, 1280x800, `anhswclient=2`): login screen and desktop drawn with our Metal layer; five minutes, two WindowServer kills and one sleep went well. Dragging a window: 57 to 60
frames a second, about 2 ms a frame on the chip, WindowServer at 58 % of a core; drawn by the processor on the same machine 128 % (that run had more load beside it). CoreAnimation's generic shader (52,923 instructions) takes 88 s to
compile, once for each driver version, beside the login screen; a new WindowServer takes it from the cache.
The login screen's clock differs from the one on other devices while ordinary programs may not use the chip: SecurityAgent has no Metal device then and hands its distance field over in another format. Lavapipe without a
device for SecurityAgent draws the same clock, and then 185 of 1,015,600 pixels differ from the chip's by more than 4 of 255.
With every branch of more than 30 instructions split up (0010 with another limit), on i915: 11,240 of the 11,276 cases pass, the same nine fail, 9 run out of registers as before, 3 lost the device and pass when repeated.

Without the chip, on Mesa's fake device: 82,184 more cases with small types or with vertex, tessellation and geometry shaders, none aborts in the compiler. `elk_test_nir_lower_small_types.cpp` compares every
lowered operation with NIR's own constant folding.

## Broadwell

On a real HD 6000 (one MacBook Air 7,2, 2026-12-30 and 31, macOS 27.3 with AnathemaBDW 0.1.1, patches 0001 to 0031): `test/mac.sh` and the drawing and compute tests 327 of 327, 2204 cases of Vulkan's CTS (1571 passed, 633 not offered, none failed), the last with the desktop drawn on the same chip. No hang.
Patch 0032 (windows) has not run there.

Without a chip: `KEXT=<folder with the Gen8 checker> standin/build.sh OUT.so gen8` builds a stand-in for a HD 6000 that isn't there: each batch goes through AnathemaBDW's own checker, refused ones fail as in macOS, nothing is computed.
2026-12-29: 8 test programs, 453 batches, none refused; `NOCHIP=1 test/second` (secondary buffers: short, long, used twice) passes, and fails with any one of 0025 to 0029 taken out. Whether the pictures are right only the chip can say: see above.

In macOS 27.3 with AnathemaBDW on a SIMULATED chip that passes over drawing and dispatches, so nothing is computed (2026-12-29, `test/mac.sh`): the same 8 programs, 641 calls, 425 of them with a batch, none refused, no fault, no hang, no panic.
`fulltest` gets 31 buffers instead of 38 there, for the kernel's limit on one program's memory. Without 0028 the checker refuses the first batch ("register not allowed", 11000001); without 0026 the user client does, before the
checker and without a line in the log: a chained batch comes with length 0. Without 0025 not run there, 0027 and 0029 only on Linux.

Haswell with 0025 to 0029: `standin/build.sh OUT.so gen7` is the same for a HD 4600 that isn't there. All 453 batches of the 8 programs are byte for byte those of the driver without them, but for one dword that differs from run to run anyway.

`test/metal.sh`: the Metal translator's 300 compute cases on such a stand-in, for either chip: 900 batches each, none refused, no abort in the compiler (without 0028 all 300 fail). Broadwell gets half and double floats, Haswell neither;
both get SIMD-groups of 32. The translator's triangle (vertex and fragment) is accepted for both, too. No value and no pixel was checked.

`test/textures.sh`: the Metal layer's binding cases (textures, samplers, texel buffers; translated AIR through `vkrun`/`vkdraw`, not the layer itself) on the same stand-ins: 16 cases, 148 batches for either chip, none refused.
`test/layer`: one job for each thing the Metal layer turns on by itself where the chip has it: stores in vertex functions, half and double floats in them and in fragment functions, 2/4/8 samples with resolve (depth and stencil to min and max too),
images of the full width, and every format the driver offers, sampled with a border, drawn into and written. 134 jobs on Broadwell, 109 on Haswell, none refused; all values right on lavapipe (111 jobs, it has 4 samples only and 87 of the formats), none computed on a stand-in.
Without any one of 0025 to 0029 no texture case and no `layer` run gets through on Broadwell. In macOS 27.3 on the SIMULATED Broadwell that passes over drawing (2026-12-29): the same 148 and 269 batches accepted by AnathemaBDW, none refused, no hang.

## Tests

`standin/` answers the Anathema backend's IOKit calls on Linux's i915, with every bound buffer pinned at its address, and refuses batches that AnathemaHSW's parser would (`checkbatch.h`); `HSW_DUMP=DIR` keeps the batches for
AnathemaHSW's `tests/parse_files.cpp`. `test/fulltest` fills the address space and the pools, `test/pipe` builds one pipeline from a fragment shader file, on the fake device, too; `BDA=1 test/pair`: a draw that reads memory right after one that reads none (patch 0014 hashed the binding table before its own entry was in it: 21 of 21 jobs wrong without the hash made anew, 0 with it, in macOS on the chip; glyphs in Safari's pages were missing). `test/gather` and `test/smallload` compare gathers and loads with values from the CPU, `test/second` adds numbers in secondary command buffers, `test/vkspin` draws turning cubes and prints a sum of all frames. `cts/runlist.sh` runs a list of conformance cases (a crash costs one case). `test/empty zero` sends every kind of dispatch without groups (0030: Broadwell's checker refused vkCmdDispatch(0, y, z)); `HSW_REFUSE=2 test/empty lost fence|idle|sem|thread`: the stand-in refuses a job, and every wait must end with VK_ERROR_DEVICE_LOST (without 0031 `sem` and `thread` wait for ever). `HSW_CONNS=8`: the kernel's limit on a program's connections.
The macOS build needs `mesa_clc` and `vtn_bindgen2` from the same Mesa tree: with older ones some copies abort in `nir_validate_shader`.
