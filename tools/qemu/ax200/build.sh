#!/usr/bin/env bash
# Builds the QEMU we test with: an emulated Intel Wi-Fi 6 AX200 (8086:2723), for testing our Wi-Fi drivers without a
# real card, and PCI capabilities linked in ascending order, which macOS needs to drive modern VirtIO devices.
# It clones one pinned QEMU release and applies patches/*.patch to it; nothing of QEMU is kept in this repository.
#
# usage: build.sh [--clean]      result: $AX200_WORK/build/qemu-system-x86_64
#   AX200_WORK   work directory (default ~/anathema-qemu): the QEMU source tree and the build
#   QEMU_URL     where to clone QEMU from (default the QEMU project's GitLab)
# Needs git, a C compiler, meson, ninja, glib2, pixman and libslirp.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
WORK=${AX200_WORK:-$HOME/anathema-qemu}
QEMU_TAG=v11.1.4
QEMU_URL=${QEMU_URL:-https://gitlab.com/qemu-project/qemu.git}
[ "${1:-}" = --clean ] && rm -rf "$WORK/qemu" "$WORK/build"
mkdir -p "$WORK"
[ -d "$WORK/qemu/.git" ] || git clone -q --depth 1 -b "$QEMU_TAG" "$QEMU_URL" "$WORK/qemu"
cd "$WORK/qemu"
[ "$(git describe --tags --exact-match 2>/dev/null)" = "$QEMU_TAG" ] || { echo "$WORK/qemu is not QEMU $QEMU_TAG (use --clean)" >&2; exit 1; }
for p in "$HERE"/patches/*.patch; do
    if git apply --check -R "$p" 2>/dev/null; then echo "already applied: $(basename "$p")"
    else git apply "$p" || { echo "$(basename "$p") does not apply (local edits in $WORK/qemu? use --clean)" >&2; exit 1; }
         echo "applied: $(basename "$p")"; fi
done
if [ ! -f "$WORK/build/build.ninja" ]; then
    mkdir -p "$WORK/build"
    (cd "$WORK/build" && "$WORK/qemu/configure" --target-list=x86_64-softmmu --enable-kvm --enable-slirp \
        --disable-docs --disable-werror)
fi
ninja -C "$WORK/build" qemu-system-x86_64
echo "built $WORK/build/qemu-system-x86_64"
