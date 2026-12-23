# hasvk for macOS over AnathemaGPU (work in progress)

Mesa's Vulkan driver for Intel's Gen7.5 (HD 4600), changed in two ways, as one patch on Mesa `6ba18df` (Mesa's MIT licence):

- What our Metal layer needs and hasvk lacks on Haswell: buffer device addresses (through one raw surface over a 1 GiB window), 64-bit and 8/16-bit integers, writes to
  64 and 128-bit storage images. Fixes: a dispatch with no groups hung the chip; a full address range is `VK_ERROR_OUT_OF_DEVICE_MEMORY`.
- `src/intel/vulkan_hasvk/anathema`: the `AnathemaGPU` user client of AnathemaHSW in place of i915. Every buffer has a fixed address below 2 GiB and stays bound; a
  submission is one batch without jumps. The kernel part owns the L3 registers, so hasvk uses its split (16 ways each for SLM, URB, data, read-only) and never writes them.

**State, 2026-12-23: has not run in macOS yet.** It builds for x86_64 macOS (from Linux). What ran, on a real HD 4600 (0412) under Linux:

| | i915 | `standin` |
|---|---|---|
| our 299 compute cases (vkrun) | 294 | 294, the same five fail |
| texture cases, triangle | all | all |
| `test/fulltest` (address space and state pools full) | right | right |

`standin/` answers the Anathema backend's IOKit calls on i915, with every bound buffer pinned at its address, and refuses batches that AnathemaHSW's parser would (`checkbatch.h`).
Of 2,204 conformance cases on it 1,348 passed, 843 are not supported, 13 did not pass. Eleven of those are timeline semaphore cases (`synchronization*.implicit`): the stand-in refused a batch with a
jump between command buffers in one of them, which the patch no longer makes. That fix is built but has not been run, and that it cures all eleven is a guess. The table's runs are from before the last changes, too
(device info, swizzling, smaller binding table blocks). Conformance cases with host-set events in command buffers hang or fail (hasvk has no event waits on gfx7) and are left out of `cts/some.txt`.

Known gaps: storage images read in vertex shaders (Mesa's vec4 backend); NaN in `sign`, `fract`, `step` and subnormal halves; no IOSurface or host memory import (the kernel part
has none yet); bit-6 swizzling of tiled memory must be off or reported by parameter 0x10b, else storage images show wrong pixels.
