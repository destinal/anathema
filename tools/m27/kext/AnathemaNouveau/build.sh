#!/bin/bash
# Builds AnathemaNouveau.kext on Linux (clang/LLVM 17 or later, make, git).
#
#   ./build.sh                     -> $ANV_OUT/AnathemaNouveau.kext   (ANV_OUT defaults to ~/anv-work/out); a local
#                                     build with NVIDIA's firmware embedded, for the builder's own machines only
#   ANV_NO_FIRMWARE=1 ./build.sh   -> the same without any NVIDIA file: the only kind we distribute (it loads the
#                                     firmware the installer put on the machine, or runs the display only)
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

# ---- NVIDIA's signed firmware for gr (3D/compute) and acr ----------------------------------------------------------
# Builds we distribute: ANV_NO_FIRMWARE=1. They contain no NVIDIA file and no licence for one; the kext reads the
# files at run time from /private/var/db/anathema-nouveau/firmware (src/kext/firmware.h), where the installer puts
# them after fetching them from linux-firmware on the user's machine (tools/install-firmware.sh), and without them
# runs the display only. A local build for the builder's own machines may embed them (the default here): fetched,
# SHA-256 checked, embedded, never committed, with their licence in the bundle's Resources (THIRD_PARTY.md at the
# repository root). Either way the kext carries the pinned table (names, sizes, SHA-256; tools/firmware.list).
FWDIR=$O/firmware
FWGEN=$O/fwgen
"$HERE/tools/gen-fwpins.sh" "$HERE/tools/firmware.list" "$FWGEN/fwpins.c"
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
BID=$(cd "$HERE" && { find src glue compat cleanroom build build.sh upstream/MANIFEST.tsv tools/firmware.list \
      tools/fetch-firmware.sh tools/embed-firmware.sh tools/gen-fwpins.sh -type f | LC_ALL=C sort | xargs cat
      cat "$FWGEN/firmware_table.c"; } | sha256sum | cut -c1-12)
F+=("-DDRV_BUILD_ID=\"$BID\"")
for f in mk persist barcheck gpu fb edid gpusync gpuconn gpuclient pipestate surffence flipcopy fwfile dispqueue dispsleep power; do
	nice -n 15 clang++ "${F[@]}" -fapple-kext -std=gnu++17 -fno-rtti -fno-exceptions \
		-mllvm -disable-atexit-based-global-dtor-lowering -c "$HERE/src/kext/$f.cpp" -o "$K/$f.o"
done
for f in info kmod_glue firmware; do nice -n 15 clang "${F[@]}" -c "$HERE/src/kext/$f.c" -o "$K/$f.o"; done
nice -n 15 clang "${F[@]}" "-I$HERE/src/kext" -c "$FWGEN/firmware_table.c" -o "$K/firmware_table.o"
nice -n 15 clang "${F[@]}" "-I$HERE/src/kext" -c "$FWGEN/fwpins.c" -o "$K/fwpins.o"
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

# a no-firmware build: no NVIDIA bytes and no NVIDIA licence in it. The embed step wrote no .incbin and an empty
# table; if fetched files happen to be at hand (an earlier local build), the binary is also scanned for their bytes.
if [ "${ANV_NO_FIRMWARE:-0}" = 1 ]; then
	! grep -q incbin "$FWGEN/firmware.s" || { echo "ANV_NO_FIRMWARE build with embedded firmware" >&2; exit 1; }
	[ ! -e "$B/Contents/Resources/LICENCE.nvidia" ] || { echo "ANV_NO_FIRMWARE build with LICENCE.nvidia" >&2; exit 1; }
	if [ -d "$FWDIR/nvidia" ]; then
		python3 -I "$HERE/tools/check-no-firmware.py" "$O/AnathemaNouveau" "$FWDIR" "$HERE/tools/firmware.list"
	fi
fi

# no build paths, user or host names in the binary
LEAK=$(strings -a "$O/AnathemaNouveau" | grep -E "$HOME|/home/|/Users/|$(id -un)|$(hostname)" | head -5 || true)
[ -z "$LEAK" ] || { echo "build paths or names in the binary:" >&2; echo "$LEAK" >&2; exit 1; }
echo "AnathemaNouveau.kext (build $BID): $(du -sh "$B" | cut -f1) in $B"
