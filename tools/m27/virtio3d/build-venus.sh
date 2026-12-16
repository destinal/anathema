#!/bin/bash
# build-venus.sh: Vulkan for macOS guests on virtio-gpu 3D, cross-built on Linux. Mesa's Venus driver (MIT) with our
# backend for AnathemaFB's user client (mesa/), the Khronos Vulkan loader (Apache-2.0), vulkaninfo (Apache-2.0), our
# vktest and anvgpu-test (MIT). Sources are fetched at pinned versions and checked; nothing of theirs is committed.
#   usage: build-venus.sh                       everything, into $OUT (default ${WORK:-~/m27}/venus)
#   SDK=path   the macOS SDK (default ${WORK:-~/m27}/sdk/MacOSX.sdk; tools/m27/kext/fetch_kernel_headers.py)
#   needs: clang/lld (LLVM 17+), llvm-ar, meson >= 1.4, ninja, cmake, python3 with mako and yaml, glslc, curl
#   output: $OUT/pkg (a tree to unpack at / in the guest) and $OUT/anathema-venus-macos-x86_64.tar.gz:
#     /Library/Anathema/Vulkan/lib/libvulkan_virtio.dylib, libvulkan.1.dylib (+ links)
#     /Library/Anathema/Vulkan/bin/{vulkaninfo,vktest,vktri,anvgpu-test}
#     /Library/Anathema/Vulkan/icd.d/anathema_venus_icd.x86_64.json
#     /usr/local/share/vulkan/icd.d/anathema_venus_icd.x86_64.json and /usr/local/lib/libvulkan{,.1}.dylib (links)
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
W=${WORK:-$HOME/m27}
SDK=${SDK:-$W/sdk/MacOSX.sdk}
OUT=${OUT:-$W/venus}
JOBS=${JOBS:-8}
PREFIX=/Library/Anathema/Vulkan
MESA=26.3.1 VK=1.4.363
log() { printf '[%s] %s\n' "$(date +%H:%M:%S)" "$*" >&2; }
die() { log "ERROR: $*"; exit 1; }
for t in clang clang++ llvm-ar llvm-ranlib llvm-install-name-tool meson ninja cmake python3 glslc curl sha256sum; do
	command -v $t >/dev/null || die "missing tool: $t"
done
[ -f "$SDK/usr/lib/libSystem.tbd" ] || die "no macOS SDK with libSystem.tbd at $SDK"
python3 -c 'import mako, yaml' 2>/dev/null || die "python3 needs mako and yaml (Mesa's generators)"
mkdir -p "$OUT/dl" "$OUT/src" "$OUT/build"

fetch() { # name url sha256
	local f=$OUT/dl/$1
	if [ ! -f "$f" ] || [ "$(sha256sum <"$f" | cut -d' ' -f1)" != "$3" ]; then
		log "fetch $1"
		curl -fsSL -o "$f.part" "$2" && mv "$f.part" "$f"
	fi
	[ "$(sha256sum <"$f" | cut -d' ' -f1)" = "$3" ] || die "$1: sha256 mismatch"
}
fetch mesa-$MESA.tar.xz https://archive.mesa3d.org/mesa-$MESA.tar.xz \
	4e4e438eac7b840a9383988cbb7c08dad8041da544b9319fc26d319fa7348961
fetch Vulkan-Headers-$VK.tar.gz https://github.com/KhronosGroup/Vulkan-Headers/archive/refs/tags/v$VK.tar.gz \
	cbaf687d3c59b9666fe080e7f8396b6b4f4d344a768ee6b337c59852f4526b68
fetch Vulkan-Loader-$VK.tar.gz https://github.com/KhronosGroup/Vulkan-Loader/archive/refs/tags/v$VK.tar.gz \
	cc520304a4d8de9a6a1699553d6090aef0c25f87ef6cbc16b7c84ebd99093264
fetch Vulkan-Tools-$VK.tar.gz https://github.com/KhronosGroup/Vulkan-Tools/archive/refs/tags/v$VK.tar.gz \
	a41172b681c2b9d40e154b0e3acd56b10e12eb910c4dbe60a1d90db0b73e01b2

log "sources"
S=$OUT/src B=$OUT/build
rm -rf "$S"/*
for f in mesa-$MESA.tar.xz Vulkan-Headers-$VK.tar.gz Vulkan-Loader-$VK.tar.gz Vulkan-Tools-$VK.tar.gz; do tar -C "$S" -xf "$OUT/dl/$f"; done
for p in "$here"/mesa/*.patch; do patch -d "$S/mesa-$MESA" -p1 --forward -s <"$p" || die "patch $(basename "$p") does not apply"; done
cp "$here/mesa/vn_renderer_anathema.c" "$repo/tools/m27/kext/AnathemaFB/AnathemaVirtGPU.h" "$S/mesa-$MESA/src/virtio/vulkan/"
# vulkaninfo without the Metal surface (AppKit, QuartzCore): Venus here has no window system yet
sed -i 's/^if(APPLE)$/if(FALSE) # anathema: no Metal surface/; s/^elseif(APPLE)$/elseif(FALSE) # anathema/' \
	"$S/Vulkan-Tools-$VK/vulkaninfo/CMakeLists.txt"

T="-target x86_64-apple-macos13 -isysroot $SDK"
cat >"$B/darwin-x86_64.ini" <<INI
[binaries]
c = ['clang', '-target', 'x86_64-apple-macos13', '-isysroot', '$SDK']
cpp = ['clang++', '-target', 'x86_64-apple-macos13', '-isysroot', '$SDK']
objc = ['clang', '-target', 'x86_64-apple-macos13', '-isysroot', '$SDK']
c_ld = 'lld'
cpp_ld = 'lld'
objc_ld = 'lld'
ar = 'llvm-ar'
strip = 'llvm-strip'
pkg-config = 'false'
install_name_tool = 'llvm-install-name-tool'
[host_machine]
system = 'darwin'
subsystem = 'macos'
kernel = 'xnu'
cpu_family = 'x86_64'
cpu = 'x86_64'
endian = 'little'
INI
cat >"$B/darwin-x86_64.cmake" <<CM
set(CMAKE_SYSTEM_NAME Darwin)
set(CMAKE_SYSTEM_PROCESSOR x86_64)
set(CMAKE_OSX_SYSROOT $SDK)
set(CMAKE_OSX_ARCHITECTURES x86_64)
set(CMAKE_OSX_DEPLOYMENT_TARGET 13.0)
set(CMAKE_C_COMPILER clang)
set(CMAKE_CXX_COMPILER clang++)
set(CMAKE_ASM_COMPILER clang)
set(CMAKE_C_COMPILER_TARGET x86_64-apple-macos13)
set(CMAKE_CXX_COMPILER_TARGET x86_64-apple-macos13)
set(CMAKE_ASM_COMPILER_TARGET x86_64-apple-macos13)
set(CMAKE_EXE_LINKER_FLAGS_INIT "-fuse-ld=lld")
set(CMAKE_SHARED_LINKER_FLAGS_INIT "-fuse-ld=lld")
set(CMAKE_MODULE_LINKER_FLAGS_INIT "-fuse-ld=lld")
set(CMAKE_AR llvm-ar)
set(CMAKE_RANLIB llvm-ranlib)
set(CMAKE_INSTALL_NAME_TOOL llvm-install-name-tool)
set(CMAKE_FIND_ROOT_PATH $SDK $B/hdr $B/stage$PREFIX)
set(CMAKE_FIND_ROOT_PATH_MODE_PROGRAM NEVER)
set(CMAKE_FIND_ROOT_PATH_MODE_LIBRARY ONLY)
set(CMAKE_FIND_ROOT_PATH_MODE_INCLUDE ONLY)
set(CMAKE_FIND_ROOT_PATH_MODE_PACKAGE ONLY)
CM

log "Vulkan headers"
rm -rf "$B/hdr-build" "$B/hdr" "$B/stage"
cmake -S "$S/Vulkan-Headers-$VK" -B "$B/hdr-build" -DCMAKE_INSTALL_PREFIX="$B/hdr" >"$B/headers.log"
cmake --install "$B/hdr-build" >>"$B/headers.log"

log "Mesa $MESA: Venus with the Anathema backend"
rm -rf "$B/mesa"
(cd "$S/mesa-$MESA" && meson setup "$B/mesa" --cross-file "$B/darwin-x86_64.ini" --buildtype=release --prefix=$PREFIX \
	-Dvulkan-drivers=virtio -Dgallium-drivers= -Dplatforms=macos -Dglx=disabled -Degl=disabled -Dgbm=disabled \
	-Dopengl=false -Dgles1=disabled -Dgles2=disabled -Dllvm=disabled -Dzstd=disabled -Dxmlconfig=disabled \
	-Dvalgrind=disabled -Dlibunwind=disabled -Dbuild-tests=false -Dvideo-codecs= -Dspirv-tools=disabled \
	-Dvulkan-layers= -Dtools=) >"$B/mesa-setup.log" 2>&1 || { tail -20 "$B/mesa-setup.log"; die "mesa setup failed"; }
nice ninja -C "$B/mesa" -j"$JOBS" src/virtio/vulkan/libvulkan_virtio.dylib src/virtio/vulkan/virtio_icd.x86_64.json \
	>"$B/mesa-build.log" 2>&1 || { grep -E "error|FAILED" "$B/mesa-build.log" | head -20; die "mesa build failed"; }

log "Vulkan loader $VK"
rm -rf "$B/loader"
cmake -S "$S/Vulkan-Loader-$VK" -B "$B/loader" -G Ninja -DCMAKE_TOOLCHAIN_FILE="$B/darwin-x86_64.cmake" \
	-DCMAKE_BUILD_TYPE=Release -DVULKAN_HEADERS_INSTALL_DIR="$B/hdr" -DCMAKE_PREFIX_PATH="$B/hdr" \
	-DCMAKE_INSTALL_PREFIX=$PREFIX -DBUILD_TESTS=OFF -DAPPLE_STATIC_LOADER=OFF >"$B/loader.log" 2>&1
nice ninja -C "$B/loader" -j"$JOBS" >>"$B/loader.log" 2>&1 || { tail -20 "$B/loader.log"; die "loader build failed"; }
DESTDIR="$B/stage" cmake --install "$B/loader" >>"$B/loader.log"

log "vulkaninfo"
rm -rf "$B/tools"
cmake -S "$S/Vulkan-Tools-$VK" -B "$B/tools" -G Ninja -DCMAKE_TOOLCHAIN_FILE="$B/darwin-x86_64.cmake" \
	-DCMAKE_BUILD_TYPE=Release -DBUILD_CUBE=OFF -DBUILD_ICD=OFF -DBUILD_TESTS=OFF -DCMAKE_INSTALL_PREFIX=$PREFIX \
	-DCMAKE_PREFIX_PATH="$B/hdr;$B/stage$PREFIX" >"$B/tools.log" 2>&1
nice ninja -C "$B/tools" -j"$JOBS" vulkaninfo >>"$B/tools.log" 2>&1 || { tail -20 "$B/tools.log"; die "vulkaninfo build failed"; }

log "vktest, vktri, anvgpu-test"
mkdir -p "$B/vktest"
for s in saxpy.comp flops.comp tri.vert tri.frag; do
	glslc -O --target-env=vulkan1.1 -mfmt=num "$here/vktest/$s" -o "$B/vktest/$(echo $s | tr . _).inc"
done
clang $T -fuse-ld=lld -O2 -I"$B/hdr/include" -I"$B/vktest" "$here/vktest/vktest.c" -L"$B/stage$PREFIX/lib" -lvulkan \
	-Wl,-rpath,$PREFIX/lib -o "$B/vktest/vktest"
mkdir -p "$B/vktri"
for s in tri.vert tri.frag; do
	glslc -O --target-env=vulkan1.1 -mfmt=num "$here/vktri/$s" -o "$B/vktri/$(echo $s | tr . _).inc"
done
clang $T -fuse-ld=lld -O2 -fobjc-arc -I"$B/hdr/include" -I"$B/vktri" "$here/vktri/vktri.m" -L"$B/stage$PREFIX/lib" -lvulkan \
	-Wl,-rpath,$PREFIX/lib -framework AppKit -framework QuartzCore -o "$B/vktri/vktri"
clang $T -fuse-ld=lld -O2 -Wall -I"$repo/tools/m27/kext/AnathemaFB" "$here/anvgpu-test.c" -framework IOKit \
	-framework CoreFoundation -o "$B/anvgpu-test"

log "package"
P=$OUT/pkg
rm -rf "$P"
mkdir -p "$P$PREFIX/lib" "$P$PREFIX/bin" "$P$PREFIX/icd.d" "$P/usr/local/share/vulkan/icd.d" "$P/usr/local/lib"
cp -a "$B/stage$PREFIX/lib/"libvulkan*.dylib "$P$PREFIX/lib/"
cp "$B/mesa/src/virtio/vulkan/libvulkan_virtio.dylib" "$P$PREFIX/lib/"
cp "$B/mesa/src/virtio/vulkan/virtio_icd.x86_64.json" "$P$PREFIX/icd.d/anathema_venus_icd.x86_64.json"
cp "$B/mesa/src/virtio/vulkan/virtio_icd.x86_64.json" "$P/usr/local/share/vulkan/icd.d/anathema_venus_icd.x86_64.json"
ln -s $PREFIX/lib/libvulkan.1.dylib "$P/usr/local/lib/libvulkan.1.dylib"
ln -s $PREFIX/lib/libvulkan.1.dylib "$P/usr/local/lib/libvulkan.dylib"
cp "$B/tools/vulkaninfo/vulkaninfo" "$B/vktest/vktest" "$B/vktri/vktri" "$B/anvgpu-test" "$P$PREFIX/bin/"
tar -C "$P" -czf "$OUT/anathema-venus-macos-x86_64.tar.gz" .
log "done: $OUT/anathema-venus-macos-x86_64.tar.gz (unpack at / in the guest as root)"
find "$P" -type f -o -type l | sed "s|^$P||" | sort
