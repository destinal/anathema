#!/bin/bash
# Reference for the installer: puts NVIDIA's GM20x firmware where AnathemaNouveau reads it at run time
# (/private/var/db/anathema-nouveau/firmware, src/kext/firmware.h), on the user's machine, at install time. Builds we
# distribute contain no NVIDIA file (ANV_NO_FIRMWARE=1); this is how the files get there instead. Not run by the
# build. Copy it or call it; it needs bash, curl and sha256sum (or shasum), nothing of macOS.
#
#   tools/install-firmware.sh --root DIR [--accept-license] [--license-only] [--from FWDIR] [--no-chown]
#
#   --root DIR        the target system's root (the mounted Data volume, e.g. /Volumes/Target; / on the machine itself)
#   --license-only    fetch NVIDIA's licence (pinned SHA-256), print it, and stop
#   --accept-license  only for a licence the user has already been shown and accepted (the installer's own licence
#                     screen, or an earlier run): it is not shown again. Without it the licence is shown (in $PAGER
#                     when stdin is a terminal) and the user must type AGREE; with no terminal and no flag the script
#                     stops with exit code 3, as `anathema-core fetch` does for Apple's licence. An acceptance this
#                     script recorded at the target for the same licence text (same SHA-256) counts as given.
#   --from FWDIR      take the files from a directory laid out as tools/fetch-firmware.sh writes it, instead of the
#                     network (each file still checked against the pinned list)
#   --no-chown        do not make the files root:wheel (tests as a normal user; the kext refuses files not owned by
#                     root, so a real install must not use it)
#
# What it does: fetches the licence (pinned like the files), has it accepted, fetches the 45 pinned files from
# linux-firmware file by file (tools/fetch-firmware.sh: tag 20261124, SHA-256 from tools/firmware.list), checks each,
# and installs them as ROOT/private/var/db/anathema-nouveau/firmware/<nvkm path> (every name an ordinary file, also
# those linux-firmware keeps as links), with LICENCE.nvidia and the acceptance record (LICENCE.nvidia.accepted: the
# licence's SHA-256, the UTC time, the linux-firmware commit) beside nvidia/. Directories 0755, files 0644, owner 0:0
# (root:wheel on macOS). The new tree is staged beside the old one and renamed into place.
# Exit codes: 0 done, 1 failed, 2 usage, 3 licence not accepted.
# SPDX-License-Identifier: MIT
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
LIST=${ANV_FIRMWARE_LIST:-$HERE/firmware.list}
ROOT="" ACCEPT=0 LICONLY=0 FROM="" CHOWN=1
usage() { sed -n '2,/^# SPDX/p' "$0" | sed 's/^# \{0,1\}//; /^SPDX/d' >&2; exit 2; }
while [ $# -gt 0 ]; do
	case $1 in
	--root) [ $# -ge 2 ] || usage; ROOT=$2; shift 2 ;;
	--accept-license) ACCEPT=1; shift ;;
	--license-only) LICONLY=1; shift ;;
	--from) [ $# -ge 2 ] || usage; FROM=$2; shift 2 ;;
	--no-chown) CHOWN=0; shift ;;
	-h|--help) usage ;;
	*) echo "install-firmware: unknown argument $1" >&2; usage ;;
	esac
done
[ -n "$ROOT" ] || [ $LICONLY = 1 ] || usage
die() { echo "install-firmware: $*" >&2; exit 1; }

sha256() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }
ok() { [ -f "$1" ] && [ ! -L "$1" ] && [ "$(wc -c < "$1" | tr -d ' ')" = "$2" ] && [ "$(sha256 "$1")" = "$3" ]; }
read -r _ COMMIT TAG < <(grep '^commit ' "$LIST")
ENTRIES=$(grep -Ev '^(#|commit |[[:space:]]*$)' "$LIST")
LICSHA=$(awk '$1 == "LICENCE.nvidia" { print $4 }' <<< "$ENTRIES")
[ -n "$LICSHA" ] || die "LICENCE.nvidia is not on $LIST"

WORK=$(mktemp -d "${TMPDIR:-/tmp}/anv-firmware.XXXXXX")
trap 'rm -rf "$WORK"' EXIT

# The files go to WORK/src, checked: from the network, or copied from --from and checked again.
get() {
	if [ -n "$FROM" ]; then
		local name src size sha n=0
		while read -r name src size sha; do
			[ $# -eq 0 ] || [ "$name" = "$1" ] || continue
			ok "$FROM/$name" "$size" "$sha" || die "$FROM/$name is missing or not the pinned file ($size bytes, SHA-256 $sha)"
			mkdir -p "$(dirname "$WORK/src/$name")"
			cp "$FROM/$name" "$WORK/src/$name"
			n=$((n + 1))
		done <<< "$ENTRIES"
		[ $n -gt 0 ] || die "nothing to take from $FROM"
	elif [ $# -gt 0 ]; then
		"$HERE/fetch-firmware.sh" --only "$1" "$WORK/src"
	else
		"$HERE/fetch-firmware.sh" "$WORK/src"
	fi
}

# ---- the licence first: nothing of NVIDIA's firmware is fetched before it is accepted --------------------------
get LICENCE.nvidia
LIC=$WORK/src/LICENCE.nvidia
ok "$LIC" "$(wc -c < "$LIC" | tr -d ' ')" "$LICSHA" || die "the licence does not match its pinned SHA-256"
if [ $LICONLY = 1 ]; then
	cat "$LIC"
	echo
	echo "(NVIDIA's licence for its GPU firmware, linux-firmware $COMMIT, SHA-256 $LICSHA)"
	exit 0
fi
BASE=$ROOT/private/var/db/anathema-nouveau
DEST=$BASE/firmware
if [ -f "$DEST/LICENCE.nvidia.accepted" ] && grep -qx "sha256 $LICSHA" "$DEST/LICENCE.nvidia.accepted"; then
	echo "install-firmware: NVIDIA's licence ${LICSHA:0:16} was accepted before ($DEST/LICENCE.nvidia.accepted)" >&2
	HOW="accepted earlier"
elif [ $ACCEPT = 1 ]; then
	echo "install-firmware: NVIDIA's licence ${LICSHA:0:16} accepted with --accept-license" >&2
	HOW="--accept-license"
elif [ ! -t 0 ]; then
	echo "install-firmware: NVIDIA's licence must be accepted: show it to the user (--license-only prints it), then" \
	     "run again with --accept-license" >&2
	exit 3
else
	if [ -n "${PAGER:-}" ]; then $PAGER "$LIC"; else cat "$LIC"; fi
	echo
	echo "That is NVIDIA's licence for its GPU firmware (from linux-firmware, SHA-256 $LICSHA)."
	echo "AnathemaNouveau needs these files for 3D and compute on GTX 900-series cards; without them it runs the display only."
	read -r -p "Type AGREE to accept it and install the firmware, anything else to stop: " answer
	[ "$answer" = AGREE ] || { echo "install-firmware: not accepted; nothing installed" >&2; exit 3; }
	HOW="typed AGREE"
fi

# ---- the files ---------------------------------------------------------------------------------------------------
get
[ $CHOWN = 0 ] || [ "$(id -u)" = 0 ] || die "must run as root to make the files root's (the kext refuses others); --no-chown is for tests only"
mkdir -p "$BASE"
chmod 0755 "$BASE"
STAGE=$(mktemp -d "$BASE/.firmware.new.XXXXXX")
n=0
while read -r name src size sha; do
	mkdir -p "$(dirname "$STAGE/$name")"
	cp "$WORK/src/$name" "$STAGE/$name"
	ok "$STAGE/$name" "$size" "$sha" || die "$STAGE/$name does not check after copying"
	case $name in nvidia/*) n=$((n + 1)) ;; esac
done <<< "$ENTRIES"
{
	echo "licence LICENCE.nvidia"
	echo "sha256 $LICSHA"
	echo "accepted $(date -u +%Y-%m-%dT%H:%M:%SZ) ($HOW)"
	echo "source linux-firmware $COMMIT (tag $TAG)"
} > "$STAGE/LICENCE.nvidia.accepted"
find "$STAGE" -type d -exec chmod 0755 {} +
find "$STAGE" -type f -exec chmod 0644 {} +
[ $CHOWN = 0 ] || chown -R 0:0 "$BASE" "$STAGE"
# the staged tree is renamed into place; the old one (if any) goes after
OLD=""
if [ -e "$DEST" ]; then OLD=$BASE/.firmware.old.$$; mv "$DEST" "$OLD"; fi
mv "$STAGE" "$DEST"
[ -z "$OLD" ] || rm -rf "$OLD"
echo "install-firmware: $n files (linux-firmware $COMMIT, all SHA-256 checked) and NVIDIA's licence in $DEST" >&2
