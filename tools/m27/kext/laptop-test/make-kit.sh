#!/bin/bash
# Packs the laptop keyboard and touchpad test for somebody with an installed Anathema 0.1.x (README.txt here is for them;
# try-driver.sh does the work on their PC).
#   make-kit.sh CORE ASSETS LICENSES OUTDIR
#   CORE      anathema-core of this commit for x86_64 macOS:
#             cargo build --release -p anathema-core --bin anathema-core --target x86_64-apple-darwin, signed ad hoc
#   ASSETS    the kexts of the release the person has installed (out of the installer image)
#   LICENSES  a folder with LICENSE and the full third-party notices (`anathema-core licenses`)
# The three drivers are taken from the kext folders beside this one, where build.sh leaves them.
# No file of Apple's goes in: the person downloads the Kernel Debug Kit from its usual place.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd); repo=$(cd "$here/../../../.." && pwd)
core=$1 assets=$2 lic=$3 out=$(cd "$4" && pwd)/anathema-laptop-test
[ -z "$(git -C "$repo" status --porcelain --untracked-files=no)" ] || { echo "uncommitted changes: the kit names its source commit" >&2; exit 1; }
[ ! -e "$out" ] && [ ! -e "$out.zip" ] || { echo "$out or its zip exists already" >&2; exit 1; }
mkdir -p "$out/assets" "$out/LICENSES"
install -m 755 "$core" "$out/anathema-core"
for k in "$assets"/*.kext; do
    case $(basename "$k") in AnathemaRGE.kext|AnathemaPS2.kext|AnathemaI2CHID.kext|AnathemaAMDGPIO.kext) ;; *) cp -R "$k" "$out/assets/" ;; esac
done
for k in AnathemaPS2 AnathemaI2CHID AnathemaAMDGPIO; do cp -R "$here/../$k/$k.kext" "$out/assets/"; done
for i in "$out"/assets/*.kext/Contents/Info.plist; do
    grep -q '<string>net\.summyt\.anathema\.' "$i" || { echo "$i is not one of our kexts" >&2; exit 1; }
done
cp "$lic"/* "$out/LICENSES/"
install -m 755 "$here/try-driver.sh" "$out/try-driver.sh"
sed -e "s/@@COMMIT@@/$(git -C "$repo" rev-parse HEAD)/" -e 's/$/\r/' "$here/README.txt" >"$out/README.txt"   # CRLF for Notepad
(cd "$out" && find . -type f ! -name SHA256SUMS | LC_ALL=C sort | xargs shasum -a 256 >../sums && mv ../sums SHA256SUMS)
(cd "$out/.." && zip -qrX9 anathema-laptop-test.zip anathema-laptop-test)
ls -l "$out.zip"; shasum -a 256 "$out.zip"
