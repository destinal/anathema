# hasvk for macOS over AnathemaGPU

Mesa's Vulkan driver for Intel's Gen7.5 (HD 4600) on our kernel part AnathemaHSW: `patches/`, fifteen commits on Mesa `6ba18df` (Mesa's MIT licence; `git am patches/*`). Each builds for Linux.

| Patches | What | Of use to Mesa itself |
|---|---|---|
| 0001-0004 | bugs on Haswell: writes to 64 and 128-bit storage images lost; `vkCmdDispatch` without groups hung the chip; one sample without attachments; 16-bit float comparisons that Gen7 doesn't have | yes |
| 0005-0006 | bugs in vertex, tessellation and geometry shaders: reading a storage image aborted; a uniform vector across 16 bytes (scalar layout) got the wrong components (from reading, not yet seen on the chip) | yes |
| 0007-0008 | full state pools fail with an error; fixed addresses below 2 GiB in place of relocations | perhaps |
| 0009-0011 | buffer device addresses through one raw surface; 8, 16 and 64-bit integers in all stages (our Metal layer needs them) | perhaps |
| 0012-0015 | macOS: device info by PCI ID, syncs without libdrm, the kernel's L3 split, the `AnathemaGPU` user client | no |

## State, 2026-12-23: runs in macOS 27.3 on a real HD 4600

In a VM with the chip passed through, as root (the user client is for our tests only: `anhsw=1 anhswclient=1`), AnathemaHSW of ae9af03e with its batch parser. No window yet: everything is drawn off screen.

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

Known gaps: tessellation, geometry shaders, transform feedback and
conditional rendering have not run in the conformance tests; views of blocks of compressed 3D images; events set by the CPU while a command buffer waits (hasvk has no event waits on gfx7); NaN in `sign`,
subnormal halves; no IOSurface or host memory import, so no windows; bit-6 swizzling of tiled memory must be off (AnathemaHSW turns it off) or reported by parameter 0x10b.

The numbers above are from before 0005, 0006 and 0010. Those three have run on Mesa's fake device only (no chip, so nothing about right results): 82,184 conformance cases with small types or
with vertex, tessellation and geometry shaders, 24,765 of them supported, and none aborts in the compiler; before, 133 of 27,413 did. `elk_test_nir_lower_small_types.cpp` compares every
lowered operation with NIR's own constant folding.

## Tests

`standin/` answers the Anathema backend's IOKit calls on Linux's i915, with every bound buffer pinned at its address, and refuses batches that AnathemaHSW's parser would (`checkbatch.h`); `HSW_DUMP=DIR` keeps the batches for
AnathemaHSW's `tests/parse_files.cpp`. `test/fulltest` fills the address space and the pools, `test/vkspin` draws turning cubes and prints a sum of all frames. `cts/runlist.sh` runs a list of conformance cases (a crash costs one case).
The macOS build needs `mesa_clc` and `vtn_bindgen2` from the same Mesa tree: with older ones some copies abort in `nir_validate_shader`.
