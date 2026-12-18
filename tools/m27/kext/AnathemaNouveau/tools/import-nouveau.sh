#!/bin/bash
# Imports nouveau's MIT-licensed files from a pinned Linux tag into upstream/.
#
#   tools/import-nouveau.sh            # fetches the tag (sparse, blobs on demand) into $ANV_WORK/linux-$TAG
#   tools/import-nouveau.sh --check    # only verifies upstream/ against MANIFEST.tsv
#
# Only files whose own header says MIT (an SPDX tag naming MIT, or the MIT permission text) are copied. Everything
# else is refused and listed in upstream/EXCLUDED.tsv with the reason, so it gets a clean-room replacement instead.
# Nobody working on this driver reads an excluded file: the script only greps the first 4000 bytes for licence text
# and never prints file contents. Files are copied byte for byte, so the upstream notices stay with them.
# SPDX-License-Identifier: MIT
set -euo pipefail
HERE=$(cd "$(dirname "$0")/.." && pwd)
TAG=v6.18.68
REPO=https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git
COMMIT=a3c82e3f4eda6662daba4bc5b67b4078cc76aa60
W=${ANV_WORK:-$HOME/anv-work}
SRC=$W/linux-$TAG
UP=$HERE/upstream
N=drivers/gpu/drm/nouveau

# What milestone 1 (GM20x device init and display) builds on, plus the display client as a reference:
#  - nvkm/: the whole core, device, subdevs and engines, except GSP-RM (Turing and later only) and gr (the 3D
#    milestone brings gr in with the signed-firmware loader)
#  - include/: nvif, nvkm, nvfw and nvhw headers (not nvrm: GSP-RM, Turing and later)
#  - nvif/: the client side of the object interface
#  - dispnv50/: nouveau's display programming on top of DRM; reference for our own mode-set client, not built
#  - the uAPI header NVK is written against
INCLUDE=("$N/nvkm" "$N/include/nvif" "$N/include/nvkm" "$N/include/nvfw" "$N/include/nvhw" "$N/nvif" "$N/dispnv50"
         include/uapi/drm/nouveau_drm.h)
EXCLUDE_RE="^$N/nvkm/subdev/gsp/rm/|^$N/nvkm/engine/gr/|/Kbuild$"

licence() {   # prints MIT-SPDX / MIT-text, or the reason it is not taken
	local h spdx
	h=$(head -c 4000 "$1")
	spdx=$(printf '%s' "$h" | grep -o 'SPDX-License-Identifier: [^*]*' | head -1 | sed 's/SPDX-License-Identifier: //; s/[[:space:]]*$//' || true)
	if [ -n "$spdx" ]; then
		[ "$spdx" = MIT ] && { echo "MIT (SPDX)"; return; }
		echo "refused: SPDX $spdx"; return
	fi
	if printf '%s' "$h" | grep -q 'Permission is hereby granted, free of charge'; then
		printf '%s' "$h" | grep -qi 'GNU General Public' && { echo "refused: MIT text and GPL text"; return; }
		echo "MIT (licence text)"; return
	fi
	printf '%s' "$h" | grep -qi 'GNU General Public' && { echo "refused: GPL text"; return; }
	echo "refused: no licence notice (kernel default GPL-2.0)"
}

check() {
	local bad=0
	while IFS=$'\t' read -r path lic sum; do
		[ "$path" = path ] && continue
		echo "$sum  $UP/$path" | sha256sum -c --quiet - || bad=1
	done < "$UP/MANIFEST.tsv"
	[ $bad = 0 ] && echo "upstream/ matches MANIFEST.tsv ($(($(wc -l < "$UP/MANIFEST.tsv") - 1)) files)"
	return $bad
}

if [ "${1:-}" = --check ]; then check; exit; fi

if [ ! -d "$SRC" ]; then
	mkdir -p "$W"
	git clone -q --depth 1 --filter=blob:none --sparse --branch "$TAG" "$REPO" "$SRC"
	git -C "$SRC" sparse-checkout set "$N" include/uapi/drm
fi
[ "$(git -C "$SRC" rev-parse HEAD)" = "$COMMIT" ] || { echo "$SRC is not $TAG ($COMMIT)" >&2; exit 1; }

rm -rf "$UP/linux"
mkdir -p "$UP/linux"
printf 'path\tlicence\tsha256\n' > "$UP/MANIFEST.tsv"
printf 'path\treason\n' > "$UP/EXCLUDED.tsv"
while read -r f; do
	[[ "$f" =~ $EXCLUDE_RE ]] && continue
	l=$(licence "$SRC/$f")
	case "$l" in
	MIT*)
		mkdir -p "$UP/linux/$(dirname "$f")"
		cp -p "$SRC/$f" "$UP/linux/$f"
		printf '%s\t%s\t%s\n' "linux/$f" "$l" "$(sha256sum "$SRC/$f" | cut -d' ' -f1)" >> "$UP/MANIFEST.tsv" ;;
	*)	printf '%s\t%s\n' "linux/$f" "${l#refused: }" >> "$UP/EXCLUDED.tsv" ;;
	esac
done < <(cd "$SRC" && for p in "${INCLUDE[@]}"; do [ -d "$p" ] && find "$p" -type f || echo "$p"; done | LC_ALL=C sort)
printf '%s %s (%s)\n' "$TAG" "$COMMIT" "$REPO" > "$UP/SOURCE"
echo "imported $(($(wc -l < "$UP/MANIFEST.tsv") - 1)) files, refused $(($(wc -l < "$UP/EXCLUDED.tsv") - 1)) (upstream/EXCLUDED.tsv)"
check
