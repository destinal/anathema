#!/bin/bash
# Fetch NVIDIA's signed GM20x firmware that nvkm's acr (gm200) and gr (gm200) request, from linux-firmware at the
# pinned commit, file by file (no clone), and check every file against the size and SHA-256 pinned in
# tools/firmware.list (the one list; see there for what is on it and why). Refuses on any mismatch.
#
#   tools/fetch-firmware.sh [--only NAME]... OUTDIR
#       -> OUTDIR/nvidia/gm20{0,4,6}/{acr,gr}/*.bin, OUTDIR/LICENCE.nvidia, OUTDIR/.source
#   --only NAME: fetch just that entry of the list (e.g. --only LICENCE.nvidia: the licence, to show it first)
#
# Layout: every name on the list is an ordinary file under its nvkm name; names linux-firmware keeps as links to
# GM200's files are copies of them. The same layout goes under the kext's runtime path (tools/install-firmware.sh).
#
# The files are NVIDIA's, under LICENCE.nvidia (redistributable, binary only, unmodified, with the licence; see
# THIRD_PARTY.md at the repository root). They go into a build output or an install only and are never committed.
# SPDX-License-Identifier: MIT
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
LIST=${ANV_FIRMWARE_LIST:-$HERE/firmware.list}
ONLY=()
while [ $# -gt 1 ]; do
	case $1 in
	--only) ONLY+=("$2"); shift 2 ;;
	*) break ;;
	esac
done
[ $# -eq 1 ] || { echo "usage: $0 [--only NAME]... OUTDIR" >&2; exit 2; }

read -r _ COMMIT TAG < <(grep '^commit ' "$LIST")
[[ $COMMIT =~ ^[0-9a-f]{40}$ ]] || { echo "fetch-firmware: no commit line in $LIST" >&2; exit 1; }
MIRRORS=(
	"https://git.kernel.org/pub/scm/linux/kernel/git/firmware/linux-firmware.git/plain/%s?id=$COMMIT"
	"https://gitlab.com/kernel-firmware/linux-firmware/-/raw/$COMMIT/%s"
)
FILES=$(grep -Ev '^(#|commit |[[:space:]]*$)' "$LIST")
if [ ${#ONLY[@]} -gt 0 ]; then
	pick=""
	for n in "${ONLY[@]}"; do
		line=$(awk -v n="$n" '$1 == n' <<< "$FILES")
		[ -n "$line" ] || { echo "fetch-firmware: $n is not on $LIST" >&2; exit 2; }
		pick+="$line"$'\n'
	done
	FILES=$pick
fi

OUT=$(mkdir -p "$1" && cd "$1" && pwd)
T=$(mktemp -d "$OUT/.fetch.XXXXXX"); trap 'rm -rf "$T"' EXIT

# plain POSIX tools (no GNU stat): the installer may run this on any system
sha256() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }
ok() { [ -f "$1" ] && [ ! -L "$1" ] && [ "$(wc -c < "$1" | tr -d ' ')" = "$2" ] && [ "$(sha256 "$1")" = "$3" ]; }

fetched=0 present=0
while read -r name src size sha; do
	[ -n "$name" ] || continue
	dst=$OUT/$name
	if ok "$dst" "$size" "$sha"; then present=$((present + 1)); continue; fi
	tmp=$T/$(echo "$src" | tr / _)
	if ! ok "$tmp" "$size" "$sha"; then
		got=0
		for m in "${MIRRORS[@]}"; do
			# shellcheck disable=SC2059
			url=$(printf "$m" "$src")
			rm -f "$tmp"
			if curl -fsSL --retry 3 --max-filesize 1048576 -o "$tmp" "$url" && ok "$tmp" "$size" "$sha"; then
				got=1; break
			fi
			echo "fetch-firmware: $src from ${url%%\?*}: missing or not the pinned file" >&2
		done
		[ $got = 1 ] || { echo "fetch-firmware: $src: no mirror gave the file with SHA-256 $sha; refusing" >&2; exit 1; }
		fetched=$((fetched + 1))
	fi
	mkdir -p "$(dirname "$dst")"
	rm -f "$dst"
	cp "$tmp" "$dst.part" && mv "$dst.part" "$dst"
	ok "$dst" "$size" "$sha" || { echo "fetch-firmware: $dst does not check after copying; refusing" >&2; exit 1; }
done <<< "$FILES"
echo "linux-firmware $COMMIT (tag $TAG)" > "$OUT/.source"
echo "fetch-firmware: linux-firmware $COMMIT: $present present, $fetched fetched, all SHA-256 checked, in $OUT" >&2
