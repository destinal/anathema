#!/usr/bin/env bash
# Everything of a release that runs in macOS' kernel or belongs to the Metal layer, built from this checkout into one
# folder for engine-bundle.sh --parts: every kext an installation gets, the Metal layer with its drivers for virtual machines
# (Venus) and for the processor (lavapipe), NVIDIA's (NVK), the HD 4600's and HD 6000's (hasvk) and the Radeon's (RADV), the last two when their kext is shipped.
#
#   tools/release/parts.sh OUT_DIR        an empty folder, not in /tmp (the drivers' build is about 15 GB, in WORK)
#
# Needs what tools/m27/kext/portable/build.sh, tools/m27/metal/assets.sh, NVClean/tools/nvk/build.sh and tools/m27/hasvk/build.sh need (SDK, KEXTLD, WORK,
# JOBS), and AnathemaRadeon/build.sh and user/build-radv.sh. Hours on a small machine; what the four scripts keep in WORK makes the next run short.
set -euo pipefail
out=$(mkdir -p "${1:?usage: parts.sh OUT_DIR}" && realpath "$1")
repo=$(cd "$(dirname "$0")/../.." && pwd)
W=${WORK:-$HOME/m27}
[ -z "$(ls -A "$out")" ] || { echo "parts.sh: $out is not empty" >&2; exit 1; }
[ -z "$(git -C "$repo" status --porcelain --untracked-files=no)" ] || { echo "parts.sh: the checkout has changes" >&2; exit 1; }
# all at once and before the first compile: the scripts below each look for their own, the last ones after an hour
miss=
for t in clang clang++ ld64.lld llvm-ar llvm-ranlib llvm-strip llvm-objdump llvm-install-name-tool llvm-config meson ninja cmake pkg-config \
	glslc glslangValidator python3 cargo curl git tar xz bwrap sha256sum; do
	command -v $t >/dev/null || miss="$miss $t"
done
for m in mako yaml packaging; do python3 -c "import $m" 2>/dev/null || miss="$miss python3:$m"; done
[ -z "$miss" ] || { echo "parts.sh: missing:$miss" >&2; exit 1; }
# NVC_SPEED=strict: in a newcomer's build the speed limits of NVClean's test only warn; what we hand on has to keep them (needs a computer without much other work)
NVC_SPEED=${NVC_SPEED:-strict} bash "$repo/tools/m27/kext/build-all.sh" "$out/assets"
mkdir -p "$out/logs" && mv "$out/assets"/*.log "$out/logs/"
bash "$repo/tools/m27/metal/assets.sh" "$out/assets"
bash "$repo/tools/m27/kext/NVClean/tools/nvk/build.sh" "$W/nvk"
nvk=$W/nvk/out/anathema-nvk-macos-x86_64.tar.gz
(cd "$W/nvk/out" && grep "$(basename "$nvk")" SHA256SUMS | sha256sum -c -)
cp "$nvk" "$out/assets/"
# only with its kext: data/kexts.json decides whether an installation has it
if grep -qE '"kext": "Anathema(HSW|BDW)".*"ship": "always"' "$repo/crates/anathema-core/data/kexts.json"; then
	bash "$repo/tools/m27/hasvk/build.sh" "$W/hasvk"
	hasvk=$W/hasvk/out/anathema-hasvk-macos-x86_64.tar.gz
	(cd "$W/hasvk/out" && grep "$(basename "$hasvk")" SHA256SUMS | sha256sum -c -)
	cp "$hasvk" "$out/assets/"
fi
if grep -q '"kext": "AnathemaRadeon".*"ship": "always"' "$repo/crates/anathema-core/data/kexts.json"; then
	SDK=${SDK:-$W/sdk/MacOSX.sdk} OUT=$W/radv bash "$repo/tools/m27/kext/AnathemaRadeon/user/build-radv.sh"
	(cd "$W/radv" && grep " anathema-radv-macos-x86_64.tar.gz" SHA256SUMS | sha256sum -c -)
	cp "$W/radv/anathema-radv-macos-x86_64.tar.gz" "$out/assets/"
fi
cargo run --manifest-path "$repo/Cargo.toml" -q --release -p anathema-core -- assets --assets "$out/assets"
git -C "$repo" rev-parse HEAD >"$out/commit"
echo "parts.sh: $(ls "$out/assets" | wc -l) parts of $(cut -c1-12 "$out/commit"), Metal layer $(bash "$repo/tools/m27/metal/mark.sh")"
