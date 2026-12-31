# Metal on Vulkan for macOS guests

A Metal device of our own for macOS 27, written clean-room under the MIT licence: Metal.framework (Apple's) loads
our plugin, which turns Metal objects into Vulkan objects and Metal's shader code (AIR, LLVM bitcode) into SPIR-V. It
runs on the Vulkan driver of the machine's card: NVK (NVIDIA), RADV (AMD), hasvk (HD 4600, HD 6000), Venus (the host's GPU through
virtio-gpu 3D, `tools/m27/virtio3d`), or lavapipe (the processor, for tests). Nothing here is used unless the kernel publishes
an accelerator that names the plugin. How the parts fit together, and how to build them all: [docs/gpu-development.md](../../../docs/gpu-development.md).

| Part | Where |
|---|---|
| Translator AIR -> SPIR-V (LLVM 23 C++ API): entry points, metadata, builtins, control flow structurising, memory, textures and samplers, vertex/fragment stages, simd groups, math with our own sequences where drivers are not precise enough | `air2spv/` (`abi.h` is the binding contract between the translator and the runtime) |
| Runtime: `_MTLDevice` subclass, buffers (sub-allocated), textures (IOSurface-backed too), samplers, compute and render pipelines, command queues and buffers, blit/compute/render encoders, events and shared events, reflection, a pipeline cache | `runtime/*.mm` |
| The gate: the bundle's only code, decides per process who gets the device | `runtime/gate.m` |
| Build: the bundle with `libanametal.dylib`, cross-built on Linux with LLVM clang and ld64.lld | `build-macos.sh`; `air2spv/build-linux.sh` for the translator on the host |
| Tests: Metal API conformance (`mtltest`, `rttest`, `r2test`), how programs end (`exittest`), a window (`mtlwin`), shared events across processes (`sevtest`), native Vulkan baselines (`vkrun`, `vkdraw`, `tests/native`), numpy references (`tests/cases.py`, `gen.py`) | `harness/`, `tests/` |
| Shader fixtures: our MSL; the AIR made from it by Apple's compiler in a VM is local test input and never committed | `fixtures/` |

## Who gets the device

Metal loads `AnathemaMetal.bundle` (in `/System/Library/Extensions`) in every process that asks for a device once
the accelerator names it (`MetalPluginName`). AnathemaGA names it by default wherever the GPU has a working 3D side
(a service with `AnathemaGPU3D` under its PCI device: AnathemaVirtGPU with VIRGL and contexts today), with the
display pipes on as well; `anametal=0` turns both off, `anaiop=0` only the pipes (`kext/AnathemaAccel/metal_policy.h`).
`+[AnathemaMetalDevice allocWithZone:]` then decides, and a process that is turned away gets no device, exactly as
without the plugin:

- no `anametal` (the default): every process, except those named in
  `/Library/Preferences/net.summyt.anathema.metal.plist`, array `Never`, or started with `ANATHEMA_METAL=0`, but only
  when the Vulkan device the layer would draw on is hardware (Venus on a host GPU, NVK, ANV). On a CPU device (the
  host's lavapipe through Venus), or none it can use, every process is turned away.
- `anametal=1`: only processes that opt in (`ANATHEMA_METAL=1` in their environment, or their name in that plist's
  array `Processes`), on any Vulkan device, lavapipe included. The desktop's own processes never get it.
- `anametal=2`: every process, on any Vulkan device, except those named under `Never` or started with `ANATHEMA_METAL=0`.
- WindowServer, in every mode: only when the GPU display path is on (AnathemaGA has display pipes and CoreDisplay's
  `useIOP`/`useIOP_onIG` are not set to NO). Otherwise it gets no Metal device of ours and composites in software.

A command buffer whose job the kernel driver cut off, or that never ran, ends with an error where the Vulkan driver exports
`vk_icdAnathemaJobStatus` (NVK, RADV; hasvk does not yet). Venus: no per-job answer in the protocol, so there the program is not told.

When WindowServer has display pipes but the layer can't draw (no driver may be used or none works, only a CPU device in the
default mode, or the layer itself is broken), its gate has AnathemaGA take the plugin and the pipes off for the boot (`kext/AnathemaAccel/metal_switch.h`; one switch,
whatever the display's driver is) and ends. AnathemaGA also does it by itself when WindowServers with pipes end one after the other (a driver that
crashes them, a layer from an older build). CoreDisplay opens the pipes before it asks for a Metal device, so only the next
WindowServer finds neither and composites in software, as with `anametal=0`. The kernel's log has the reason and, for wrong
file rights, the commands that repair them (`dmesg | grep "drawn in software"`, also `AnathemaMetalOffWhy` on AnathemaGA in ioreg).
This bundle and `AnathemaAccel.kext` belong to one build. The kext looks for `Contents/MacOS/AnathemaMetalGate`; before the switch
existed that file was called `AnathemaMetal`, so a kext and a bundle from the two sides of it don't find each other and the
screen is drawn in software.
Where this bundle is not installed at all (the installer's systems, pipeline builds without it), no gate runs: AnathemaGA
looks for it when the first display-pipe client opens and, without it, takes both off itself (no restart).

Processes that get the device load the implementation (`Contents/Frameworks/libanametal.dylib`: translator, LLVM's
bitcode reader, the Vulkan runtime); the rest stay as light as before. The layer opens its Vulkan drivers itself:
every `libvulkan_NAME.dylib` in `AnathemaMetal-MARK.bundle/Contents/Resources/Vulkan/lib` (the package `tools/m27/virtio3d/build-vulkan.sh` makes),
lavapipe (`libvulkan_lvp.dylib`) last. It asks neither Khronos' loader nor manifests: those are for programs that use Vulkan
themselves. The files and every folder above them must belong to root and be writable by nobody else, without symbolic links:

MARK is 16 hex digits over the sources (`mark.sh`), also in the bundle's name (`AnathemaMetal-MARK.bundle`): AnathemaAccel and the
layer use only what was built with them. The builds leave the mark out of the names in their packages; anathema-rootapply
puts it in when it installs. By hand: copy into a fresh folder as root, never take over one that others could write to.

A driver that isn't is left out, and the log says which and why (`log show --predicate 'subsystem == "net.summyt.anathema"'`);
with none left the desktop is drawn in software. `ANATHEMA_METAL_VK=llvmpipe` picks lavapipe where both are there. Variables
of the layer and its drivers (`ANATHEMA_METAL_*`, `MESA_*`, ...) count only in programs without the hardened runtime.

## Build

    tools/m27/virtio3d/build-vulkan.sh            # the Vulkan package and, for lavapipe, a static LLVM for macOS
    SDK=... LLVM_MACOS=<its OUT>/llvm SPIRV_HEADERS=... VULKAN_HEADERS=... \
      VULKAN_LOADER_DIR=<its OUT>/pkg/Library/Anathema/Vulkan/lib tools/m27/metal/build-macos.sh

Output: `out-macos/AnathemaMetal.bundle` (copy to `/System/Library/Extensions` in the guest) and the test programs.

What ships: `tools/m27/metal/assets.sh DIR` runs both and puts `AnathemaMetal.bundle` and
`anathema-vulkan-macos-x86_64.tar.gz` (about 12 MB and 23 MB, licence texts inside) into an assets folder.
`anathema-core build` installs them in every system whose assets have them: the bundle in `/System/Library/Extensions`,
the package's `/Library/Anathema/Vulkan` in it as `Contents/Resources/Vulkan` (sandboxed programs, WebKit's GPU process among
them, may read and run code there but not in `/Library/Anathema`). Its test programs (`bin`) and its files
for `/usr/local` (links and manifests for Khronos' loader) are left out: a program that brings the loader finds our drivers only with
`VK_DRIVER_FILES=/System/Library/Extensions/AnathemaMetal-MARK.bundle/Contents/Resources/Vulkan/icd.d/NAME.json`.
The GUI installer image takes them from its bundle or `tools/m27/gui/image/build.sh --metal DIR`. With a hardware Vulkan
device processes get Metal; on a CPU device or none the gate turns Metal and the display pipes off for the boot
(software desktop). WindowServer composites with Metal only in a `build --gpu` image (IOPresentment on).

## Tests

Each harness file's header says how it runs. The AIR fixtures are made in a guest with `fixtures/regen.sh`.

    mtltest -n N CASE.mf      a compute case through Metal, checked against its numpy reference
    rttest                    runtime cases (queues, command buffers, events, shared events, lifetimes, errors)
    exittest                  programs that end, crash or fork while the GPU works for them; 100 short programs
    r2test                    rendering cases (pipelines, textures, IOSurfaces, depth/stencil, blending, MSAA)
    mtlwin                    a triangle in a CAMetalLayer window
    tests/run.py              the same cases on the host: AIR -> SPIR-V -> spirv-val -> vkrun on a Vulkan device
    tests/optable.py          one case per Metal function (math in float and half, integers of every width, packing), as
                              MSL and as AIR, expected values from a real Mac's GPU (`tests/ref/ops.npz`)
    mtlref                    a few hundred small results of formats, samplers, texture types, blending, depth, stencil, raster
                              rules, draws, argument buffers, SIMD-groups, fast math, heaps, Core Image's filters; `tests/refdiff.py tests/ref/mtlref.txt.gz OUT`
                              compares them with a real Mac's
    tests/rosetta/run.sh      the same on a Mac alone: Apple's device and our layer (x86_64 under Rosetta, lavapipe) side by side
    astccheck                 (Mac) our ASTC decoder against an Apple GPU's, random blocks of all 14 sizes; how to build it is in tests/astccheck.mm
    mlscan FILE.metallib...   which compiled libraries do not load, which of their functions the translator refuses
    tests/reference.sh        runs the cases on a Mac with Apple's own Metal and saves what it computed
