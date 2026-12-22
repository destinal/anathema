#!/bin/bash
# run.sh WORK [NAMEPART...]: on an Apple silicon Mac with Rosetta and clang: builds the layer for x86_64, runs harness/mtlref on
# Apple's Metal (the reference) and on the layer over lavapipe, and compares the two. No system file is changed and nothing is
# installed; the pipeline caches are off. Under Rosetta lavapipe has no 16-bit floats, no BC/RGB9E5 fetches (they crash in its
# own code) and 4-lane subgroups; on a guest's Venus those work.
# WORK/deps must hold what a Linux build made (tools/m27/virtio3d/build-vulkan.sh, build-macos.sh):
#   include/ (LLVM's, Vulkan-Headers', SPIRV-Headers'), lib/ (the static LLVM for macOS), Library/ (the Vulkan package),
#   fillbytes.inc, llvmlibs.txt (llvm-config --link-static --libs bitreader core linker passes transformutils scalaropts ipo analysis support)
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
W=$(cd "${1:?usage: run.sh WORK [NAMEPART...]}" && pwd); shift
mkdir -p "$W/obj"
make -f "$here/Makefile" -j"${JOBS:-5}" R="$W" all
export ANATHEMA_METAL_NO_PIPELINE_CACHE=1 MESA_SHADER_CACHE_DISABLE=true
bash "$here/../mtlref.sh" "$W/mtlref-native" "$W/ref.txt" "$@"
bash "$here/../mtlref.sh" "$W/mtlref" "$W/ours.txt" -l "$W/libanametal.dylib" "$@"
python3 "$here/../refdiff.py" "$W/ref.txt" "$W/ours.txt"
