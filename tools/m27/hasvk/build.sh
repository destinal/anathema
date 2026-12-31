#!/usr/bin/env bash
# build.sh DIR: hasvk (Mesa's Vulkan driver for Intel's Gen7.5) over the AnathemaGPU user client, for x86_64 macOS, on any Linux, without Apple's SDK.
# The same way as NVK's ../kext/NVClean/tools/nvk/build.sh, with its compilers, its headers and its sandbox: the same bytes on every machine and in every folder.
# Everything it makes and fetches stays in DIR (about 4 GB). Run it again to go on where it stopped; after a change here, take a new DIR.
#
# DIR/out gets
#   anathema-hasvk-macos-x86_64.tar.gz   for an installer's assets folder: the driver, its manifest for the Vulkan loader, the licence texts
#   libvulkan_intel_hasvk.dylib, hasvk-files.json (hash, size, mode and cdhash of the files in the tarball, for an updater), SHA256SUMS
#
# Mesa's assertions stay in: every test this driver has passed ran with them.
# Needs: bash curl git python3 (3.12+) tar xz bubblewrap. JOBS=N.
set -euo pipefail
MESA=6ba18dfde6c2698bd0f5f895e54c3fa6b56d53b0; MESA_URL=${MESA_URL:-https://gitlab.freedesktop.org/mesa/mesa.git https://github.com/chaotic-cx/mesa-mirror.git}
T=x86_64-apple-macos13 PREFIX=/Library/Anathema/Vulkan LIB=libvulkan_intel_hasvk.dylib
ZIG=zig-x86_64-linux-0.17.1 ZIG_SHA=3581863e3cbcfd0fce0efc682ce7e9e93da96668a977791d356a26d2a7e9b17a
ZIG_URL=${ZIG_URL:-https://zig.squirl.dev https://zig.linus.dev/zig https://pkg.machengine.org/zig https://ziglang.org/download/0.17.1}
# what the driver's C++ (its shader compiler) takes from macOS's libc++
CXX_NAMES='__ZNSt11logic_errorC2EPKc, __ZNSt12length_errorD1Ev, __ZNSt20bad_array_new_lengthC1Ev, __ZNSt20bad_array_new_lengthD1Ev, __ZSt9terminatev, __ZTISt12length_error,
 __ZTISt20bad_array_new_length, __ZTVN10__cxxabiv117__class_type_infoE, __ZTVN10__cxxabiv120__si_class_type_infoE, __ZTVSt12length_error, __ZdaPv, __ZdaPvm, __ZdlPv, __ZdlPvm, __Znam, __Znwm,
 ___cxa_allocate_exception, ___cxa_begin_catch, ___cxa_free_exception, ___cxa_pure_virtual, ___cxa_throw, ___gxx_personality_v0'
say() { echo "== $*"; }; die() { echo "build.sh: $*" >&2; exit 1; }
here=$(cd "$(dirname "$0")" && pwd)

fetch() { # file sha256 url...
	local f=$1 sha=$2 u; shift 2
	for u in "$@"; do
		if [ -f "$f" ] && echo "$sha  $f" | sha256sum -c --quiet 2> /dev/null; then return; fi
		curl -fsSL --retry 5 --retry-all-errors --speed-limit 20000 --speed-time 30 -o "$f.part" "$u" && mv "$f.part" "$f" || true
	done
	echo "$sha  $f" | sha256sum -c --quiet || die "$f is not the file expected"
}

outside() {
	[ $# = 1 ] || { sed -n '2,4p' "$0"; exit 2; }
	for t in curl git python3 tar xz bwrap sha256sum; do command -v $t > /dev/null || die "$t is missing (see the list on top of this file)"; done
	local nvk; nvk=$(cd "$here/../kext/NVClean/tools/nvk" && pwd)
	mkdir -p "$1"; W=$(cd "$1" && pwd); mkdir -p "$W/w"/{dl,log,hasvk} "$W/dl"
	recipe=$({ cat "$here/build.sh" "$here"/patches/*.patch; cd "$nvk" && cat rootfs.py package.py debian.lock patches/0004-*.patch $(find sdk -type f | LC_ALL=C sort); } | sha256sum | cut -d' ' -f1)
	[ ! -e "$W/recipe" ] || [ "$(cat "$W/recipe")" = "$recipe" ] || die "$W was begun with another version of these files: take a new folder"
	echo "$recipe" > "$W/recipe"

	[ -e "$W/root.ok" ] || { say "compilers"; rm -rf "$W/root"; python3 "$nvk/rootfs.py" make "$W/root" "$W/dl"; touch "$W/root.ok"; }
	[ -e "$W/w/mesa.ok" ] || { say "Mesa $MESA"; rm -rf "$W/w/mesa"; git init -q "$W/w/mesa"
		for u in $MESA_URL; do timeout 900 git -C "$W/w/mesa" -c http.lowSpeedLimit=1000 -c http.lowSpeedTime=30 fetch -q --depth 1 "$u" $MESA && break; done
		git -C "$W/w/mesa" -c advice.detachedHead=false -c core.autocrlf=false checkout -q $MESA || die "Mesa could not be fetched"
		for p in "$here"/patches/*.patch "$nvk"/patches/0004-*.patch; do git -C "$W/w/mesa" apply "$p" || die "$p does not apply"; done
		touch "$W/w/mesa.ok"; }
	say "Zig's headers"; fetch "$W/w/dl/zig.tar.xz" $ZIG_SHA $(for u in $ZIG_URL; do echo "$u/$ZIG.tar.xz"; done)

	# No network, no environment, nothing of this machine but the kernel
	bwrap --unshare-all --die-with-parent --clearenv --ro-bind "$W/root" / --bind "$W/w" /build --ro-bind "$nvk" /nvk --ro-bind "$here" /build/hasvk --dev /dev --proc /proc --tmpfs /tmp \
		--hostname anathema --chdir /build --setenv HOME /build --setenv LC_ALL C.UTF-8 --setenv TZ UTC --setenv SOURCE_DATE_EPOCH 0 \
		--setenv PATH /build/bin:/usr/lib/llvm-19/bin:/usr/bin:/usr/sbin --setenv JOBS "${JOBS:-$(nproc)}" /usr/bin/bash /build/hasvk/build.sh --inside
	mkdir -p "$W/out"; cp "$W/w/out"/* "$W/out/"
	(cd "$W/out" && ls -l && cat SHA256SUMS)
}

inside() {
	W=/build; cd $W; umask 022; mkdir -p bin; export SDKROOT=$W/sdk
	# as NVK's build.sh makes it (what is patched there and why is said there)
	[ -e sdk.ok ] || { say "headers and link stubs"; rm -rf zig sdk; mkdir -p zig sdk/usr/lib
		tar xf dl/zig.tar.xz -C zig --strip-components=1 --wildcards '*/lib/libc/include/any-darwin-any' '*/lib/libc/darwin' '*/lib/libcxx/include'
		cp -r zig/lib/libc/include/any-darwin-any sdk/usr/include
		python3 -I -c 'import re, sys; sys.stdout.write(re.sub(r",\s*arm64e\.x1-\w+|arm64e\.x1-\w+,\s*", "", sys.stdin.read()))' < zig/lib/libc/darwin/libSystem.tbd > sdk/usr/lib/libSystem.tbd
		for l in c m; do ln -s libSystem.tbd sdk/usr/lib/lib$l.tbd; done
		mkdir -p sdk/usr/include/c++; cp -r zig/lib/libcxx/include sdk/usr/include/c++/v1; cp /nvk/sdk/c++/__config_site sdk/usr/include/c++/v1/
		grep -rl 'zig patch: instead of including __config_site' sdk/usr/include/c++/v1 | xargs sed -i 's|^/\* zig patch: instead of including __config_site.*|#include <__config_site>|'
		printf -- '--- !tapi-tbd\ntbd-version: 4\ntargets: [ x86_64-macos ]\ninstall-name: /usr/lib/libc++.1.dylib\nexports:\n  - targets: [ x86_64-macos ]\n    symbols: [ %s ]\n...\n' "$CXX_NAMES" > sdk/usr/lib/libc++.tbd
		for f in IOKit CoreFoundation; do D=sdk/System/Library/Frameworks/$f.framework; mkdir -p "$D"; cp -r "/nvk/sdk/$f" "$D/Headers"
			{ printf -- '--- !tapi-tbd\ntbd-version: 4\ntargets: [ x86_64-macos ]\ninstall-name: /System/Library/Frameworks/%s.framework/Versions/A/%s\nexports:\n  - targets: [ x86_64-macos ]\n    symbols: [ ' $f $f
			  { grep -hoE '\b(IO|kCFType|CF)[A-Za-z0-9]+(\(| *;)' "/nvk/sdk/$f/"*.h | tr -d '(; ' | grep -vE 'Ref$|^CFIndex|^CFNumberType$|CallBacks$|^CFSTR|^IOReturn$|^IOOptionBits$' || true; [ $f = IOKit ] || echo "kCFTypeDictionaryKeyCallBacks kCFTypeDictionaryValueCallBacks __CFConstantStringClassReference"; } |
				tr ' ' '\n' | sort -u | sed 's/^/_/' | paste -sd, ; printf ' ]\n...\n'; } > "$D/$f.tbd"; done
		touch sdk.ok; }

	local off="-Dgallium-drivers= -Dglx=disabled -Degl=disabled -Dgbm=disabled -Dopengl=false -Dgles1=disabled -Dgles2=disabled -Dzstd=disabled -Dxmlconfig=disabled
		-Dexpat=disabled -Dvalgrind=disabled -Dlibunwind=disabled -Dbuild-tests=false -Dvideo-codecs= -Dtools="
	export MESA_GIT_SHA1_OVERRIDE=$MESA
	[ -e tools.ok ] || { say "Mesa's shader compilers"; rm -rf tools
		meson setup tools mesa --buildtype=release --wrap-mode=nodownload -Dvulkan-drivers= -Dllvm=enabled -Dshared-llvm=enabled -Dmesa-clc=enabled -Dinstall-mesa-clc=true \
			-Dprecomp-compiler=enabled -Dinstall-precomp-compiler=true -Dplatforms= $off > log/tools.setup 2>&1 || { tail -5 log/tools.setup; die "see log/tools.setup"; }
		nice -n 39 ninja -C tools -j "$JOBS" src/compiler/clc/mesa_clc src/compiler/spirv/vtn_bindgen2 > log/tools 2>&1 || { tail -5 log/tools; die "see log/tools"; }
		cp tools/src/compiler/clc/mesa_clc tools/src/compiler/spirv/vtn_bindgen2 bin/; touch tools.ok; }

	[ -e mac.ok ] || { say "configure for macOS"; rm -rf mac
		local c="'-target', '$T', '-isysroot', '$W/sdk', '-Wno-nullability-completeness', '-ffile-prefix-map=$W=.'"
		cat > mac.ini <<-X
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
		# no shader cache on disk and so no zlib: the Metal layer keeps its own
		# macos: programs with a window (patch 0032)
		meson setup mac mesa --cross-file mac.ini --buildtype=release -Db_ndebug=false --prefix=$PREFIX --wrap-mode=nodownload -Dvulkan-drivers=intel_hasvk -Dllvm=disabled -Dmesa-clc=system \
			-Dprecomp-compiler=system -Dspirv-tools=disabled -Dzlib=disabled -Dshader-cache=disabled -Dplatforms=macos $off > log/mac.setup 2>&1 || { tail -5 log/mac.setup; die "see log/mac.setup"; }
		touch mac.ok; }
	say "hasvk for macOS"
	local v=src/intel/vulkan_hasvk
	build() { nice -n 39 ninja -C mac -j "$JOBS" $v/$LIB $v/intel_hasvk_icd.x86_64.json > log/mac 2>&1 ||
		{ grep -E '^FAILED|error|undefined|>>>' log/mac | cut -c1-220 | head -30; die "see log/mac"; }; }
	[ ! -e nulls.ok ] || export VK_ENTRYPOINTS_MISSING=$W/nulls
	build
	# a second round without the names nothing implements, which macOS would look for in every program that starts Vulkan (NVK's patch 0004)
	[ -e nulls.ok ] || { say "again without the names nothing implements"
		llvm-nm -m -u mac/$v/$LIB | sed -n 's/.*weak external _\([A-Za-z0-9_]*\) (dynamically looked up)$/\1/p' > nulls; [ -s nulls ] || die "no names without an implementation: has Mesa changed?"
		find mac -name '*entrypoints.c' -delete; touch nulls.ok; export VK_ENTRYPOINTS_MISSING=$W/nulls; build; }

	say "package"; rm -rf out pkg; mkdir -p out pkg$PREFIX/lib pkg$PREFIX/LICENSES/hasvk pkg/usr/local/share/vulkan/icd.d
	local d=pkg$PREFIX/lib/$LIB m=pkg/usr/local/share/vulkan/icd.d/anathema_hasvk_icd.x86_64.json l=pkg$PREFIX/LICENSES/hasvk
	cp mac/$v/$LIB $d; cp mac/$v/intel_hasvk_icd.x86_64.json $m; cp $d out/
	python3 -I /nvk/package.py licences mac mesa - $l $v/$LIB > log/licences || { cat log/licences; die "the licences are not in order: see log/licences"; }
	{ echo "hasvk, Mesa's Vulkan driver for Intel's 4th generation Core processors, built for Anathema (https://anathema.summyt.net)."
	  echo "Source: Mesa $MESA (https://gitlab.freedesktop.org/mesa/mesa) with these patches from tools/m27/hasvk/patches and tools/m27/kext/NVClean/tools/nvk/patches:"
	  (cd /build/hasvk/patches && sha256sum *.patch; cd /nvk/patches && sha256sum 0004-*.patch); } > $l/SOURCE.txt
	check $d $m
	find pkg -type d -exec chmod 755 {} +; find pkg -type f -exec chmod 644 {} +; chmod 755 $d out/$LIB
	tar -C pkg --sort=name --format=ustar --mtime=@0 --owner=0 --group=0 --numeric-owner -cf - . | gzip -n9 > out/anathema-hasvk-macos-x86_64.tar.gz
	python3 -I /nvk/package.py files pkg hasvk > out/hasvk-files.json
	(cd out && sha256sum anathema-hasvk-macos-x86_64.tar.gz $LIB hasvk-files.json > SHA256SUMS)
}

check() { # driver manifest: what would only be missed on a Mac, or by somebody else
	local bad f
	llvm-nm -m -u "$1" > log/imports
	bad=$(grep 'dynamically looked up' log/imports || true); [ -z "$bad" ] || die "names without a library: $(head -5 <<< "$bad")"
	bad=$(llvm-objdump --macho --dylibs-used "$1" | tail -n +2 | awk '{ print $1 }' |
		grep -vxE "@rpath/$LIB|/usr/lib/(libSystem\.B|libc\+\+\.1)\.dylib|/System/Library/Frameworks/(IOKit|CoreFoundation)\.framework/Versions/A/(IOKit|CoreFoundation)" || true)
	[ -z "$bad" ] || die "a library nobody said macOS has: $bad"
	[ "$(llvm-objdump --macho --dylib-id "$1" | tail -1)" = @rpath/$LIB ] || die "another install name"
	llvm-nm --defined-only --extern-only "$1" | awk '{ print $3 }' | sort > log/exports
	grep -qx _vk_icdGetInstanceProcAddr log/exports || die "the loader's entry point is not exported"
	bad=$(grep -vxE '_vk_icd(GetInstanceProcAddr|GetPhysicalDeviceProcAddr|NegotiateLoaderICDInterfaceVersion)|_anathema_gpu_enumerate' log/exports || true); [ -z "$bad" ] || die "other exports than the loader's: $(head -5 <<< "$bad")"
	llvm-objdump --macho --private-headers "$1" > log/headers
	grep -q 'minos 13.0' log/headers || die "another minimum of macOS"
	for f in LC_UUID LC_CODE_SIGNATURE; do grep -q $f log/headers || die "no $f"; done
	grep -q "\"library_path\": *\"$PREFIX/lib/$LIB\"" "$2" || die "the manifest names another library: $(cat "$2")"
	# no place of this build and nobody's home, in either kind of text
	for f in "$1" "$2"; do
		bad=$(python3 -I -c 'import re, sys
b = open(sys.argv[1], "rb").read()
for t in [b.decode("latin-1")] + [m.group().decode("utf-16-le") for m in re.finditer(rb"(?:[\x20-\x7e]\0){5,}", b)]:
    for m in re.finditer(r"[\x20-\x7e]*(/build/|/nvk/|/home/|/Users/|/root/)[\x20-\x7e]*", t): print(m.group()[:200])' "$f")
		[ -z "$bad" ] || die "paths in $f: $(head -3 <<< "$bad")"; done
}

if [ "${1:-}" = --inside ]; then inside; else outside "$@"; fi
