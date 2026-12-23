#!/bin/bash
# Packs the driver test for somebody with an installed Anathema and no network (README.txt here is for them; try-driver.sh
# does the work on their PC).
#   make-kit.sh CORE ASSETS RGE_KEXT LICENSES OUTDIR
#   CORE      anathema-core of this commit for x86_64 macOS:
#             cargo build --release -p anathema-core --bin anathema-core --target x86_64-apple-darwin, signed ad hoc
#   ASSETS    the kexts of the release the person has installed (out of the installer image), without AnathemaRGE
#   RGE_KEXT  AnathemaRGE.kext, built by ../AnathemaRGE/build.sh (on Linux: ../portable/build.sh ../AnathemaRGE)
#   LICENSES  a folder with LICENSE and the full third-party notices (`anathema-core licenses`)
# No file of Apple's goes in: the person downloads the Kernel Debug Kit from its usual place.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd); repo=$(cd "$here/../../../.." && pwd)
core=$1 assets=$2 rge=$3 lic=$4 out=$(cd "$5" && pwd)/anathema-driver-test
[ -z "$(git -C "$repo" status --porcelain --untracked-files=no)" ] || { echo "uncommitted changes: the kit names its source commit" >&2; exit 1; }
[ ! -e "$out" ] && [ ! -e "$out.zip" ] || { echo "$out or its zip exists already" >&2; exit 1; }
mkdir -p "$out/assets" "$out/LICENSES"
install -m 755 "$core" "$out/anathema-core"
for k in "$assets"/*.kext; do
    [ "$(basename "$k")" = AnathemaRGE.kext ] || cp -R "$k" "$out/assets/"
done
cp -R "$rge" "$out/assets/AnathemaRGE.kext"
grep -q 'Realtek Semiconductor' "$out/assets/AnathemaRGE.kext/Contents/Resources/rge-license"
for i in "$out"/assets/*.kext/Contents/Info.plist; do
    grep -q '<string>net\.summyt\.anathema\.' "$i" || { echo "$i is not one of our kexts" >&2; exit 1; }
done
cp "$lic"/* "$out/LICENSES/"
install -m 755 "$here/../try-driver.sh" "$out/try-driver.sh"
sed -e "s/@@COMMIT@@/$(git -C "$repo" rev-parse HEAD)/" -e 's/$/\r/' "$here/README.txt" >"$out/README.txt"   # CRLF for Notepad
(cd "$out" && find . -type f ! -name SHA256SUMS | LC_ALL=C sort | xargs shasum -a 256 >../sums && mv ../sums SHA256SUMS)
(cd "$out/.." && zip -qrX9 anathema-driver-test.zip anathema-driver-test)
ls -l "$out.zip"; shasum -a 256 "$out.zip"
