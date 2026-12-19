#!/usr/bin/env bash
# Puts the online installer's live image on a DRAFT installer release and lists it in SHA256SUMS, so sign-sums.sh signs
# it with everything else. The image is built on a Linux machine (tools/m27/online/build.sh), not by CI. This never
# signs and never publishes.
#
#   tools/release/add-image.sh installer-vX.Y.Z anathema-online-installer-X.Y.Z-x86_64.img.zst
#
# The file name must be the one the flasher (crates/anathema-flash, download.rs `image_name`) looks for.
set -euo pipefail

die() { echo "add-image: $*" >&2; exit 1; }

[ $# -eq 2 ] || die "usage: add-image.sh TAG IMAGE.img.zst"
tag=$1 image=$2
repo=${ANATHEMA_REPO:-summythq/anathema}
[[ $tag =~ ^installer-v([0-9]+\.[0-9]+\.[0-9]+)$ ]] || die "$tag is not an installer-vX.Y.Z tag"
ver=${BASH_REMATCH[1]}
name=$(basename "$image")
[ "$name" = "anathema-online-installer-$ver-x86_64.img.zst" ] || die "the file must be called anathema-online-installer-$ver-x86_64.img.zst"
[ -f "$image" ] || die "no file $image"
command -v gh > /dev/null || die "gh is not installed"
[ "$(gh release view "$tag" --repo "$repo" --json isDraft --jq .isDraft)" = true ] || die "$tag in $repo is not a draft release: not touching it"

# zstd must be able to read it all the way (a truncated upload would be signed otherwise)
if command -v zstd > /dev/null; then zstd -tq "$image" || die "$name is not a valid zstd file"; fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
gh release download "$tag" --repo "$repo" --pattern SHA256SUMS --dir "$tmp" || die "the draft has no SHA256SUMS yet (run the Installer release workflow first)"
sum=$(shasum -a 256 "$image" | cut -d' ' -f1)
{ grep -v -F -- "  $name" "$tmp/SHA256SUMS" || true; echo "$sum  $name"; } > "$tmp/new"
# keep `version:` on line 1 if the file has it
mv "$tmp/new" "$tmp/SHA256SUMS"
if grep -q '^version:' "$tmp/SHA256SUMS"; then
    { grep '^version:' "$tmp/SHA256SUMS"; grep -v '^version:' "$tmp/SHA256SUMS"; } > "$tmp/new" && mv "$tmp/new" "$tmp/SHA256SUMS"
fi
# the signed file must not name a stale signature
gh release delete-asset "$tag" SHA256SUMS.sig --repo "$repo" --yes 2> /dev/null || true
gh release upload "$tag" "$image" "$tmp/SHA256SUMS" --repo "$repo" --clobber
echo "add-image: $name ($sum) is on the draft $tag. Next: tools/release/sign-sums.sh $tag"
