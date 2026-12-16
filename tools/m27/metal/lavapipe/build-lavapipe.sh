#!/bin/bash
# build-lavapipe.sh: a CPU Vulkan driver for macOS guests, cross-built on Linux. Mesa's lavapipe (MIT) on llvmpipe's
# JIT, a static LLVM for x86_64-apple-macos (Apache-2.0 WITH LLVM-exception), the Khronos Vulkan loader and vulkaninfo
# (Apache-2.0). It is the Vulkan device the Metal layer runs on when there is no GPU. Sources are fetched at pinned
# versions and checked; nothing of theirs is committed.
#   usage: build-lavapipe.sh                    everything, into $LVP (default ${WORK:-~/m27}/lavapipe)
#   SDK=path   the macOS SDK (default ${WORK:-~/m27}/sdk/MacOSX.sdk; tools/m27/kext/fetch_kernel_headers.py)
#   FORCE_LLVM=1  rebuild LLVM even if $LVP/out/llvm is complete (the slow part: ~7 min at -j8 on a 20-thread host)
#   needs: clang/lld/llvm-ar/llvm-tblgen 23.1.5 and the host libLLVM 23 (the version must match LLVM below: the host
#     tblgen generates the target's tables and the host libLLVM runs the target's llvm-config), meson >= 1.4, ninja,
#     cmake, python3 with mako and yaml, curl
#   output in $LVP/out:
#     llvm/        static LLVM 23.1.5 for x86_64-apple-macos13: include/, lib/libLLVM*.a, bin/llvm-config (a Linux
#                  program that answers for the macOS libs; meson and other builds query it as a cross llvm-config)
#     pkg/ and anathema-lavapipe-macos-x86_64.tar.gz (unpack at / in the guest):
#       /Library/Anathema/Vulkan/lib/libvulkan_lvp.dylib, libvulkan.1.dylib (+ links)
#       /Library/Anathema/Vulkan/bin/vulkaninfo
#       /Library/Anathema/Vulkan/icd.d/anathema_lvp_icd.x86_64.json
#     The ICD is deliberately not put in /usr/local/share/vulkan/icd.d (Venus lives there). In the guest:
#       VK_DRIVER_FILES=/Library/Anathema/Vulkan/icd.d/anathema_lvp_icd.x86_64.json \
#       DYLD_LIBRARY_PATH=/Library/Anathema/Vulkan/lib /Library/Anathema/Vulkan/bin/vulkaninfo --summary
#     (vulkaninfo dlopens libvulkan.dylib; the Venus package's /usr/local/lib links also work.)
#
# Linking LLVM into another macOS x86_64 library (the Metal layer needs BitReader, Core, Support):
#   CXXFLAGS: -target x86_64-apple-macos13 -isysroot $SDK $($LVP/out/llvm/bin/llvm-config --cxxflags)
#             (= -I$LVP/out/llvm/include -std=c++17 -D__STDC_CONSTANT_MACROS -D__STDC_FORMAT_MACROS
#                -D__STDC_LIMIT_MACROS -fno-exceptions)
#   LDFLAGS:  $(llvm-config --ldflags) $(llvm-config --libs --link-static bitreader core support)
#             $(llvm-config --system-libs --link-static), linked with clang++ (which adds -lc++), that is:
#             -L$LVP/out/llvm/lib -lLLVMBitReader -lLLVMCore -lLLVMRemarks -lLLVMBinaryFormat -lLLVMTargetParser
#             -lLLVMBitstreamReader -lLLVMSupport -lLLVMDemangle -lm
#   LLVM is built with RTTI, without exceptions, assertions off. lavapipe exports only its vk_icd* entry points, so
#   its own copy of LLVM is invisible to other images. Do the same in the Metal layer (-Wl,-exported_symbols_list
#   and -Wl,-dead_strip): otherwise its LLVM's weak C++ definitions are exported and dyld coalesces them with any
#   other image that exports the same ones.
#
# The JIT on macOS: llvmpipe runs MCJIT with SectionMemoryManager, and LLVM's Unix Memory.inc maps the code RW and
# then mprotects it RX, without MAP_JIT. x86_64 macOS allows that for any process without the hardened runtime; a
# hardened client needs com.apple.security.cs.allow-unsigned-executable-memory (allow-jit alone is not enough,
# since the pages are not MAP_JIT).
#
# Mesa needs one patch here (0001-*.patch): on darwin the ICD exported all of the static LLVM (Mach-O has no
# version scripts), so it gets an exported symbols list with the three vk_icd* entry points, plus -dead_strip.
# The dylib keeps its local symbols (~10 MB of the ~67 MB) so crash logs in the guest are readable.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
W=${WORK:-$HOME/m27}
SDK=${SDK:-$W/sdk/MacOSX.sdk}
LVP=${LVP:-$W/lavapipe}
JOBS=${JOBS:-8}
PREFIX=/Library/Anathema/Vulkan
LLVM=23.1.5 MESA=26.3.1 VK=1.4.363
log() { printf '[%s] %s\n' "$(date +%H:%M:%S)" "$*" >&2; }
die() { log "ERROR: $*"; exit 1; }
for t in clang clang++ llvm-ar llvm-ranlib llvm-install-name-tool llvm-tblgen llvm-config meson ninja cmake python3 curl \
	sha256sum; do
	command -v $t >/dev/null || die "missing tool: $t"
done
[ -f "$SDK/usr/lib/libSystem.tbd" ] || die "no macOS SDK with libSystem.tbd at $SDK"
python3 -c 'import mako, yaml' 2>/dev/null || die "python3 needs mako and yaml (Mesa's generators)"
# the host tblgen writes the target's tables and the host libLLVM runs its llvm-config: both must be this LLVM
[ "$(llvm-config --version)" = "$LLVM" ] || die "host LLVM is $(llvm-config --version), need $LLVM"
D=$LVP/dl S=$LVP/src B=$LVP/build OUT=$LVP/out
mkdir -p "$D" "$S" "$B" "$OUT"

fetch() { # name url sha256
	local f=$D/$1
	if [ ! -f "$f" ] || [ "$(sha256sum <"$f" | cut -d' ' -f1)" != "$3" ]; then
		log "fetch $1"
		curl -fsSL -o "$f.part" "$2" && mv "$f.part" "$f"
	fi
	[ "$(sha256sum <"$f" | cut -d' ' -f1)" = "$3" ] || die "$1: sha256 mismatch"
}
fetch llvm-project-$LLVM.src.tar.xz \
	https://github.com/llvm/llvm-project/releases/download/llvmorg-$LLVM/llvm-project-$LLVM.src.tar.xz \
	fb50b1eac93ddeb3aa8dab4cfe324dff74f4a9c2bdee6160c9e36188f8d06a6e
fetch mesa-$MESA.tar.xz https://archive.mesa3d.org/mesa-$MESA.tar.xz \
	4e4e438eac7b840a9383988cbb7c08dad8041da544b9319fc26d319fa7348961
fetch Vulkan-Headers-$VK.tar.gz https://github.com/KhronosGroup/Vulkan-Headers/archive/refs/tags/v$VK.tar.gz \
	cbaf687d3c59b9666fe080e7f8396b6b4f4d344a768ee6b337c59852f4526b68
fetch Vulkan-Loader-$VK.tar.gz https://github.com/KhronosGroup/Vulkan-Loader/archive/refs/tags/v$VK.tar.gz \
	cc520304a4d8de9a6a1699553d6090aef0c25f87ef6cbc16b7c84ebd99093264
fetch Vulkan-Tools-$VK.tar.gz https://github.com/KhronosGroup/Vulkan-Tools/archive/refs/tags/v$VK.tar.gz \
	a41172b681c2b9d40e154b0e3acd56b10e12eb910c4dbe60a1d90db0b73e01b2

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

# LLVM: the components Mesa's meson.build asks for with llvmpipe + lavapipe on darwin (llvm_modules: bitwriter engine
# mcdisassembler core executionengine scalaropts transformutils instcombine native all-targets mcjit, optional
# coroutines lto), plus what the Metal layer links (bitreader irreader analysis)
LLVM_COMPONENTS="bitwriter engine mcdisassembler core executionengine scalaropts transformutils instcombine native
	all-targets mcjit coroutines lto passes ipo bitreader irreader analysis support"
L=$OUT/llvm
if [ -n "${FORCE_LLVM:-}" ] || [ ! -f "$L/.done" ]; then
	log "LLVM $LLVM sources"
	rm -rf "$S/llvm-project-$LLVM.src" "$B/llvm" "$L"
	# only llvm/, its cmake helpers and libc/ (LLVM's Support uses libc's shared math headers): clang, mlir, lldb
	# etc. are most of the tarball
	tar -C "$S" -xf "$D/llvm-project-$LLVM.src.tar.xz" llvm-project-$LLVM.src/llvm llvm-project-$LLVM.src/cmake \
		llvm-project-$LLVM.src/third-party llvm-project-$LLVM.src/libc
	log "LLVM configure"
	# the host's llvm-tblgen stands in for every tablegen (llvm-min-tblgen too), so no native tools are built;
	# LLVM_CONFIG_PATH keeps cmake from planning a native llvm-config build. No zlib/zstd/xml/ffi: nothing here
	# reads compressed sections, and each would be one more macOS library to link.
	cmake -S "$S/llvm-project-$LLVM.src/llvm" -B "$B/llvm" -G Ninja -DCMAKE_TOOLCHAIN_FILE="$B/darwin-x86_64.cmake" \
		-DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$L" -DLLVM_ENABLE_ASSERTIONS=OFF \
		-DLLVM_TARGETS_TO_BUILD=X86 -DLLVM_HOST_TRIPLE=x86_64-apple-darwin22.0.0 \
		-DLLVM_DEFAULT_TARGET_TRIPLE=x86_64-apple-darwin22.0.0 \
		-DLLVM_TABLEGEN=/usr/bin/llvm-tblgen -DLLVM_NATIVE_TOOL_DIR=/usr/bin -DLLVM_CONFIG_PATH=/usr/bin/llvm-config \
		-DLLVM_ENABLE_RTTI=ON -DLLVM_ENABLE_EH=OFF -DLLVM_ENABLE_PROJECTS= -DLLVM_ENABLE_RUNTIMES= \
		-DLLVM_BUILD_TOOLS=OFF -DLLVM_BUILD_UTILS=OFF -DLLVM_INCLUDE_UTILS=OFF -DLLVM_INCLUDE_TESTS=OFF \
		-DLLVM_INCLUDE_EXAMPLES=OFF -DLLVM_INCLUDE_BENCHMARKS=OFF -DLLVM_INCLUDE_DOCS=OFF -DLLVM_BUILD_DOCS=OFF \
		-DLLVM_ENABLE_BINDINGS=OFF -DLLVM_ENABLE_OCAMLDOC=OFF -DLLVM_ENABLE_ZLIB=OFF -DLLVM_ENABLE_ZSTD=OFF \
		-DLLVM_ENABLE_LIBXML2=OFF -DLLVM_ENABLE_LIBEDIT=OFF -DLLVM_ENABLE_LIBPFM=OFF -DLLVM_ENABLE_FFI=OFF \
		-DLLVM_ENABLE_CURL=OFF -DLLVM_ENABLE_HTTPLIB=OFF -DLLVM_BUILD_LLVM_DYLIB=OFF -DLLVM_LINK_LLVM_DYLIB=OFF \
		-DBUILD_SHARED_LIBS=OFF >"$B/llvm-configure.log" 2>&1 || { tail -30 "$B/llvm-configure.log"; die "llvm configure failed"; }

	log "llvm-config (host program, answers for the macOS libs)"
	# llvm-config.cpp compiled against this tree's generated BuildVariables.inc and LibraryDependencies.inc, linked
	# to the host's libLLVM (same version). Placed in $L/bin it reports $L/include and $L/lib.
	mkdir -p "$L/bin"
	mkconfig() { # dir with the .inc files to use
		clang++ -std=c++17 -O1 -I"$1" -I"$B/llvm/tools/llvm-config" -I"$B/llvm/include" \
			-I"$S/llvm-project-$LLVM.src/llvm/include" "$S/llvm-project-$LLVM.src/llvm/tools/llvm-config/llvm-config.cpp" \
			-o "$L/bin/llvm-config" -L"$(llvm-config --libdir)" -l:libLLVM.so."${LLVM%.*}" \
			-Wl,-rpath,"$(llvm-config --libdir)"
	}
	mkconfig "$B/llvm/tools/llvm-config"
	# nothing is built yet, so llvm-config names every library the components need as "missing"
	targets=$("$L/bin/llvm-config" --libnames --link-static $LLVM_COMPONENTS 2>&1 \
		| sed -n 's|.*missing: .*/lib\(LLVM[^/]*\)\.a$|\1|p' || true)
	[ -n "$targets" ] || die "llvm-config cannot resolve the components"
	log "LLVM build: $(echo $targets | wc -w) libraries"
	nice -n 10 ninja -C "$B/llvm" -j"$JOBS" $targets llvm-headers >"$B/llvm-build.log" 2>&1 \
		|| { grep -E "error|FAILED" "$B/llvm-build.log" | head -20; die "llvm build failed"; }
	nice -n 10 ninja -C "$B/llvm" install-llvm-headers >>"$B/llvm-build.log" 2>&1 || die "llvm header install failed"
	mkdir -p "$L/lib"
	for t in $targets; do cp "$B/llvm/lib/lib$t.a" "$L/lib/"; done
	# rebuild llvm-config with the components we did not build marked not installed: meson asks --shared-mode and
	# --components for "all", which would otherwise fail on the missing archives or offer components we lack
	mkdir -p "$B/llvm-config-inst"
	awk -v lib="$L/lib" '/^ *\{ "[^"]*", "LLVM[^"]*", true,/ {
		split($0, f, "\""); if (system("test -f " lib "/lib" f[4] ".a")) sub(/, true,/, ", false,") } { print }' \
		"$B/llvm/tools/llvm-config/LibraryDependencies.inc" >"$B/llvm-config-inst/LibraryDependencies.inc"
	mkconfig "$B/llvm-config-inst"
	"$L/bin/llvm-config" --libfiles --link-static $LLVM_COMPONENTS >/dev/null || die "installed LLVM is incomplete"
	[ "$("$L/bin/llvm-config" --shared-mode)" = static ] || die "llvm-config does not see a complete static LLVM"
	touch "$L/.done"
fi

log "sources"
rm -rf "$S/mesa-$MESA" "$S/Vulkan-Headers-$VK" "$S/Vulkan-Loader-$VK" "$S/Vulkan-Tools-$VK"
for f in mesa-$MESA.tar.xz Vulkan-Headers-$VK.tar.gz Vulkan-Loader-$VK.tar.gz Vulkan-Tools-$VK.tar.gz; do tar -C "$S" -xf "$D/$f"; done
for p in "$here"/*.patch; do
	[ -e "$p" ] || continue
	patch -d "$S/mesa-$MESA" -p1 --forward -s <"$p" || die "patch $(basename "$p") does not apply"
done
# vulkaninfo without the Metal surface (AppKit, QuartzCore): lavapipe here is headless
sed -i 's/^if(APPLE)$/if(FALSE) # anathema: no Metal surface/; s/^elseif(APPLE)$/elseif(FALSE) # anathema/' \
	"$S/Vulkan-Tools-$VK/vulkaninfo/CMakeLists.txt"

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
llvm-config = '$L/bin/llvm-config'
[host_machine]
system = 'darwin'
subsystem = 'macos'
kernel = 'xnu'
cpu_family = 'x86_64'
cpu = 'x86_64'
endian = 'little'
INI

log "Vulkan headers"
rm -rf "$B/hdr-build" "$B/hdr" "$B/stage"
cmake -S "$S/Vulkan-Headers-$VK" -B "$B/hdr-build" -DCMAKE_INSTALL_PREFIX="$B/hdr" >"$B/headers.log"
cmake --install "$B/hdr-build" >>"$B/headers.log"

log "Mesa $MESA: lavapipe on llvmpipe"
# no window system (headless and compute is the job), no GL; static LLVM so the dylib carries its own JIT
rm -rf "$B/mesa"
(cd "$S/mesa-$MESA" && meson setup "$B/mesa" --cross-file "$B/darwin-x86_64.ini" --buildtype=release --prefix=$PREFIX \
	-Dvulkan-drivers=swrast -Dgallium-drivers= -Dplatforms= -Dglx=disabled -Degl=disabled -Dgbm=disabled \
	-Dopengl=false -Dgles1=disabled -Dgles2=disabled -Dllvm=enabled -Dshared-llvm=disabled -Dcpp_rtti=true \
	-Dzstd=disabled -Dxmlconfig=disabled -Dexpat=disabled -Dvalgrind=disabled -Dlibunwind=disabled \
	-Dbuild-tests=false -Dvideo-codecs= -Dspirv-tools=disabled -Dvulkan-layers= -Dtools=) \
	>"$B/mesa-setup.log" 2>&1 || { tail -30 "$B/mesa-setup.log"; die "mesa setup failed"; }
nice -n 10 ninja -C "$B/mesa" -j"$JOBS" src/gallium/targets/lavapipe/libvulkan_lvp.dylib \
	src/gallium/targets/lavapipe/lvp_icd.x86_64.json >"$B/mesa-build.log" 2>&1 \
	|| { grep -E "error|FAILED" "$B/mesa-build.log" | head -20; die "mesa build failed"; }

log "Vulkan loader $VK"
rm -rf "$B/loader"
cmake -S "$S/Vulkan-Loader-$VK" -B "$B/loader" -G Ninja -DCMAKE_TOOLCHAIN_FILE="$B/darwin-x86_64.cmake" \
	-DCMAKE_BUILD_TYPE=Release -DVULKAN_HEADERS_INSTALL_DIR="$B/hdr" -DCMAKE_PREFIX_PATH="$B/hdr" \
	-DCMAKE_INSTALL_PREFIX=$PREFIX -DBUILD_TESTS=OFF -DAPPLE_STATIC_LOADER=OFF >"$B/loader.log" 2>&1
nice -n 10 ninja -C "$B/loader" -j"$JOBS" >>"$B/loader.log" 2>&1 || { tail -20 "$B/loader.log"; die "loader build failed"; }
DESTDIR="$B/stage" cmake --install "$B/loader" >>"$B/loader.log"

log "vulkaninfo"
rm -rf "$B/tools"
cmake -S "$S/Vulkan-Tools-$VK" -B "$B/tools" -G Ninja -DCMAKE_TOOLCHAIN_FILE="$B/darwin-x86_64.cmake" \
	-DCMAKE_BUILD_TYPE=Release -DBUILD_CUBE=OFF -DBUILD_ICD=OFF -DBUILD_TESTS=OFF -DCMAKE_INSTALL_PREFIX=$PREFIX \
	-DCMAKE_PREFIX_PATH="$B/hdr;$B/stage$PREFIX" >"$B/tools.log" 2>&1
nice -n 10 ninja -C "$B/tools" -j"$JOBS" vulkaninfo >>"$B/tools.log" 2>&1 || { tail -20 "$B/tools.log"; die "vulkaninfo build failed"; }

log "package"
P=$OUT/pkg
rm -rf "$P"
mkdir -p "$P$PREFIX/lib" "$P$PREFIX/bin" "$P$PREFIX/icd.d"
cp -a "$B/stage$PREFIX/lib/"libvulkan*.dylib "$P$PREFIX/lib/"
cp "$B/mesa/src/gallium/targets/lavapipe/libvulkan_lvp.dylib" "$P$PREFIX/lib/"
cp "$B/mesa/src/gallium/targets/lavapipe/lvp_icd.x86_64.json" "$P$PREFIX/icd.d/anathema_lvp_icd.x86_64.json"
cp "$B/tools/vulkaninfo/vulkaninfo" "$P$PREFIX/bin/"
tar -C "$P" -czf "$OUT/anathema-lavapipe-macos-x86_64.tar.gz" .
log "done: $OUT/anathema-lavapipe-macos-x86_64.tar.gz (unpack at / in the guest as root)"
find "$P" -type f -o -type l | sed "s|^$P||" | sort
