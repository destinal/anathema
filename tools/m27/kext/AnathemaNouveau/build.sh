#!/bin/bash
# Builds AnathemaNouveau.kext on Linux (clang/LLVM 17 or later, make, git).
#
#   ./build.sh            -> $ANV_OUT/AnathemaNouveau.kext   (ANV_OUT defaults to ~/anv-work/out)
#
# nvkm and the Linux API shim: build/nvkm.mk (one internalised Mach-O object). The IOKit side: clang against
# MacKernelSDK at a pinned commit (as NVClean). The link: anathema-kextld (cargo build --release -p anathema-kc
# --bin anathema-kextld; point ANATHEMA_KEXTLD at it). Nothing fetched here is committed.
# SPDX-License-Identifier: MIT
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
W=${ANV_WORK:-$HOME/anv-work}
O=${ANV_OUT:-$W/out}
J=${JOBS:-8}
SDK_COMMIT=3f750085caa17ec3a7880f11c11bf4f48cd6a164
SDK=${MACKERNELSDK:-$W/MacKernelSDK}
KEXTLD=${ANATHEMA_KEXTLD:-$(command -v anathema-kextld || true)}
mkdir -p "$W" "$O"

"$HERE/tools/import-nouveau.sh" --check
if [ ! -d "$SDK" ]; then
	git clone -q https://github.com/acidanthera/MacKernelSDK.git "$SDK"
	git -C "$SDK" checkout -q "$SDK_COMMIT"
fi
[ "$(git -C "$SDK" rev-parse HEAD)" = "$SDK_COMMIT" ] || { echo "MacKernelSDK is not at $SDK_COMMIT" >&2; exit 1; }
[ -x "$KEXTLD" ] || { echo "anathema-kextld not found (set ANATHEMA_KEXTLD)" >&2; exit 1; }

# ---- nvkm (Linux API shim, clean-room headers, glue): one object exporting only anv_* ---------------------------
# ANV_SKIP_NVKM=1 links the anv-nvkm.o already in $O/kext (while someone else is changing glue/).
[ "${ANV_SKIP_NVKM:-0}" = 1 ] || nice -n 15 make -s -f "$HERE/build/nvkm.mk" OUT="$O" -j"$J" kext

# ---- NVIDIA's signed firmware for gr (3D/compute) and acr: fetched, SHA-256 checked, embedded; never committed -----
# ANV_NO_FIRMWARE=1 builds a kext without it (nvkm then leaves gr and acr off). The files' licence (LICENCE.nvidia,
# THIRD_PARTY.md at the repository root) goes into the bundle's Resources with them.
FWDIR=$O/firmware
FWGEN=$O/fwgen
if [ "${ANV_NO_FIRMWARE:-0}" = 1 ]; then
	"$HERE/tools/embed-firmware.sh" --none "$FWGEN"
else
	"$HERE/tools/fetch-firmware.sh" "$FWDIR"
	"$HERE/tools/embed-firmware.sh" "$FWDIR" "$FWGEN"
fi

# ---- the IOKit side ----------------------------------------------------------------------------------------------
S=$SDK/Headers
K=$O/iokit
mkdir -p "$K"
F=(-target x86_64-apple-macos12 -mkernel -fno-builtin -nostdinc "-I$S" -DKERNEL -DKERNEL_PRIVATE -DAPPLE -DNeXT -O2
   -Wall -Wno-unused-parameter -Wno-inconsistent-missing-override "-ffile-prefix-map=$HERE=anvnouveau")
BID=$(cd "$HERE" && { find src glue compat cleanroom build build.sh upstream/MANIFEST.tsv tools/fetch-firmware.sh \
      tools/embed-firmware.sh -type f | LC_ALL=C sort | xargs cat; cat "$FWGEN/firmware_table.c"; } | sha256sum | cut -c1-12)
F+=("-DDRV_BUILD_ID=\"$BID\"")
for f in mk persist barcheck gpu fb edid gpusync gpuconn gpuclient pipestate surffence; do
	nice -n 15 clang++ "${F[@]}" -fapple-kext -std=gnu++17 -fno-rtti -fno-exceptions \
		-mllvm -disable-atexit-based-global-dtor-lowering -c "$HERE/src/kext/$f.cpp" -o "$K/$f.o"
done
for f in info kmod_glue firmware; do nice -n 15 clang "${F[@]}" -c "$HERE/src/kext/$f.c" -o "$K/$f.o"; done
nice -n 15 clang "${F[@]}" "-I$HERE/src/kext" -c "$FWGEN/firmware_table.c" -o "$K/firmware_table.o"
clang -target x86_64-apple-macos12 -c "$FWGEN/firmware.s" -o "$K/firmware_data.o"

# ---- link and bundle -----------------------------------------------------------------------------------------------
# ANV_EXTRA_OBJS: more objects to link (a local stand-in for a part of the anv_* API that is not written yet; never
# for a release build)
EXTRA=()
[ -z "${ANV_EXTRA_OBJS:-}" ] || { read -r -a EXTRA <<< "$ANV_EXTRA_OBJS"; echo "linking extra objects: ${EXTRA[*]}" >&2; }
"$KEXTLD" -o "$O/AnathemaNouveau" "$O/kext/anv-nvkm.o" "$K"/*.o "${EXTRA[@]}"
B=$O/AnathemaNouveau.kext
rm -rf "$B"
mkdir -p "$B/Contents/MacOS"
cp "$HERE/src/kext/Info.plist" "$B/Contents/"
cp "$O/AnathemaNouveau" "$B/Contents/MacOS/"
if [ "${ANV_NO_FIRMWARE:-0}" != 1 ]; then
	mkdir -p "$B/Contents/Resources"
	cp "$FWDIR/LICENCE.nvidia" "$B/Contents/Resources/LICENCE.nvidia"
fi

# no build paths, user or host names in the binary
LEAK=$(strings -a "$O/AnathemaNouveau" | grep -E "$HOME|/home/|/Users/|$(id -un)|$(hostname)" | head -5 || true)
[ -z "$LEAK" ] || { echo "build paths or names in the binary:" >&2; echo "$LEAK" >&2; exit 1; }
echo "AnathemaNouveau.kext (build $BID): $(du -sh "$B" | cut -f1) in $B"
