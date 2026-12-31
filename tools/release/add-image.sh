#!/usr/bin/env bash
# Puts the installer's live image, and the files that go with it, on a DRAFT installer release and lists them
# in SHA256SUMS, so sign-sums.sh signs them with everything else. They are built on a Linux machine, not by CI. This
# never signs and never publishes.
#
#   tools/release/add-image.sh installer-vX.Y.Z FILE...
#
# The files it takes, each with the version of the tag in its name:
#
#   anathema-online-installer-X.Y.Z-x86_64.img.zst         the installer, the one the flasher looks for
#                                                          (crates/anathema-flash, download.rs `image_name`)
#   ...-x86_64.img.zip                                     the same image for other USB writers
#   ...-licenses.tar[.zst]                                 licences and sources, published next to the image
#
# The image needs CARD_TEST=DIR: the results of
# `tools/m27/gui/e2e.py IMAGE.img TARGET --out DIR --card venus ...` with this very image. What it installed has to draw its
# desktop on a graphics card: 0.1.0 to 0.1.3 never did, and every test disk of ours did. CARD_TEST="none: REASON" goes on
# without and says so.
set -euo pipefail

die() { echo "add-image: $*" >&2; exit 1; }

[ $# -ge 2 ] || die "usage: add-image.sh TAG FILE..."
tag=$1; shift
repo=${ANATHEMA_REPO:-summythq/anathema}
[[ $tag =~ ^installer-v([0-9]+\.[0-9]+\.[0-9]+)$ ]] || die "$tag is not an installer-vX.Y.Z tag"
stem=anathema-online-installer-${BASH_REMATCH[1]}
crates=$(cd -- "$(dirname -- "$0")/../.." && pwd)/THIRD_PARTY_CRATES.txt
# everything is checked before the release is touched
for file in "$@"; do
    name=$(basename "$file")
    case $name in
        "$stem-x86_64.img.zst" | "$stem-x86_64.img.zip" | "$stem-licenses.tar" | "$stem-licenses.tar.zst") ;;
        *) die "$name is not a file of $tag (the names are at the top of this script)" ;;
    esac
    [ -f "$file" ] || die "no file $file"
    python3 -I "$(dirname "$0")/check-paths.py" "$file" || die "$name failed the check for paths of a build machine"
    # a truncated file would be signed otherwise
    case $name in
        *.zst) if command -v zstd > /dev/null; then zstd -tq "$file" || die "$name is not a valid zstd file"; fi ;;
        *.zip) python3 -I -c 'import sys, zipfile; sys.exit(zipfile.ZipFile(sys.argv[1]).testzip() is not None)' "$file" 2> /dev/null || die "$name is not a valid zip file" ;;
        *.tar) tar -tf "$file" > /dev/null 2>&1 || die "$name is not a valid tar file" ;;
    esac
    if [ "$name" = "$stem-x86_64.img.zst" ]; then
        case ${CARD_TEST:-} in
            "none: "?*) echo "add-image: NOT TESTED whether an installation from $name draws on a graphics card (${CARD_TEST#none: })" >&2 ;;
            "") die "$name needs CARD_TEST=DIR, the results of tools/m27/gui/e2e.py --card venus with it (see the top of this script)" ;;
            *) python3 -I -c '
import json, sys
d = sys.argv[1]
try:
    image, drawn = json.load(open(d + "/install.json"))["image_sha256"], json.load(open(d + "/boot-card.json"))["drawn"]
except (OSError, ValueError, KeyError) as e:
    sys.exit(f"add-image: {d} has no finished run of e2e.py --card venus: {e!r}")
if image != sys.argv[2]:
    sys.exit(f"add-image: {d} is about another image ({image[:16]}, this one is {sys.argv[2][:16]})")
if drawn.get("card") is not True:
    sys.exit(f"add-image: in {d} the processor drew the desktop, not the graphics card: {drawn}")
' "$CARD_TEST" "$(zstd -dcq "$file" | if command -v sha256sum > /dev/null; then sha256sum; else shasum -a 256; fi | cut -d' ' -f1)" || exit 1 ;;
        esac
    fi
    # the archive that goes with an image has the licences of the Rust crates in it, as they are in this checkout
    case $name in *-licenses.tar | *-licenses.tar.zst)
        case $name in *.zst) unpack=(zstd -dcq) ;; *) unpack=(cat) ;; esac
        "${unpack[@]}" "$file" | python3 -I -c '
import sys, tarfile
want, found = open(sys.argv[1], "rb").read(), []
with tarfile.open(fileobj=sys.stdin.buffer, mode="r|") as t:
    for m in t:
        if m.isfile() and m.name.rsplit("/", 1)[-1] == "THIRD_PARTY_CRATES.txt":
            found.append(t.extractfile(m).read() == want)
sys.exit(not found or not all(found))' "$crates" || die "$name does not hold THIRD_PARTY_CRATES.txt as it is in this checkout" ;;
    esac
done
command -v gh > /dev/null || die "gh is not installed"
[ "$(gh release view "$tag" --repo "$repo" --json isDraft --jq .isDraft)" = true ] || die "$tag in $repo is not a draft release: not touching it"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
gh release download "$tag" --repo "$repo" --pattern SHA256SUMS --dir "$tmp" || die "the draft has no SHA256SUMS yet (run the Installer release workflow first)"
for file in "$@"; do
    name=$(basename "$file")
    sum=$( (sha256sum "$file" 2>/dev/null || shasum -a 256 "$file") | cut -d' ' -f1)
    [ ${#sum} = 64 ] || die "no checksum of $file (needs sha256sum or shasum)"
    awk -v name="$name" '$2 != name' "$tmp/SHA256SUMS" > "$tmp/new"
    echo "$sum  $name" >> "$tmp/new"
    mv "$tmp/new" "$tmp/SHA256SUMS"
    echo "add-image: $sum  $name"
done
# keep `version:` on line 1 if the file has it
if grep -q '^version:' "$tmp/SHA256SUMS"; then
    { grep '^version:' "$tmp/SHA256SUMS"; grep -v '^version:' "$tmp/SHA256SUMS"; } > "$tmp/new" && mv "$tmp/new" "$tmp/SHA256SUMS"
fi
# the signed file must not name a stale signature
gh release delete-asset "$tag" SHA256SUMS.sig --repo "$repo" --yes 2> /dev/null || true
gh release upload "$tag" "$@" "$tmp/SHA256SUMS" --repo "$repo" --clobber
echo "add-image: $# file(s) are on the draft $tag. Next: tools/release/sign-sums.sh $tag"
