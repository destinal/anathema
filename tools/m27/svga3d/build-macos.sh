#!/bin/bash
# build-macos.sh [setup]: the driver for macOS x86_64, without LLVM, talking to AnathemaFB's service AnathemaSVGA3D
# MESA = Mesa with the patches of mesa/, OUT = an empty folder, SDK = a macOS SDK; needs clang, lld, llvm-ar, meson, ninja
set -euo pipefail
: "${MESA:?}" "${OUT:?}" "${SDK:?}"; mkdir -p "$OUT/tmp"; export TMPDIR="$OUT/tmp"; cd "$OUT"
if [ "${1:-}" = setup ]; then
c="'-target', 'x86_64-apple-macos13', '-isysroot', '$SDK', '-Wno-nullability-completeness'"
cat > mac.ini <<X
[binaries]
c = ['clang', $c]
cpp = ['clang++', $c]
objc = ['clang', $c]
objcpp = ['clang++', $c]
c_ld = 'lld'
cpp_ld = 'lld'
objc_ld = 'lld'
objcpp_ld = 'lld'
ar = 'llvm-ar'
strip = 'llvm-strip'
[built-in options]
c_link_args = ['-Wl,-S']
cpp_link_args = ['-Wl,-S']
[host_machine]
system = 'darwin'
cpu_family = 'x86_64'
cpu = 'x86_64'
endian = 'little'
X
nice -n 39 meson setup mac "$MESA" --cross-file mac.ini --buildtype=release -Db_ndebug=false --prefix=/Library/Anathema/Vulkan -Dgallium-drivers=svga -Dvulkan-drivers=swrast \
  -Dllvm=disabled -Dspirv-tools=disabled -Dzlib=disabled -Dshader-cache=disabled -Dplatforms= -Dglx=disabled -Degl=disabled -Dgbm=disabled -Dopengl=false \
  -Dgles1=disabled -Dgles2=disabled -Dzstd=disabled -Dxmlconfig=disabled -Dexpat=disabled -Dvalgrind=disabled -Dlibunwind=disabled -Dbuild-tests=false -Dvideo-codecs= -Dtools=
fi
L=src/gallium/targets/lavapipe/libvulkan_lvp.dylib
build() { nice -n 39 chrt -b 0 ninja -C mac -k 0 -j12 $L src/gallium/targets/lavapipe/lvp_icd.x86_64.json; }
[ ! -e mac/nulls ] || export VK_ENTRYPOINTS_MISSING=$PWD/mac/nulls
build
# a second round without the names nothing implements (NVK's patch 0004), which macOS would look for in every loaded library
[ -e mac/nulls ] || { llvm-nm -m -u mac/$L | sed -n 's/.*weak external _\([A-Za-z0-9_]*\) (dynamically looked up)$/\1/p' > mac/nulls; [ -s mac/nulls ]
  find mac -name '*entrypoints.c' -delete; export VK_ENTRYPOINTS_MISSING=$PWD/mac/nulls; build; }
if llvm-nm -m -u mac/$L | grep 'dynamically looked up'; then echo "names without a library"; exit 1; fi
