#!/bin/bash
# Packs the NVIDIA test for somebody with an installed Anathema 0.1.0 to 0.1.2 (README.txt is for them, try-nvidia.sh does the
# work on their PC).
#   make-kit.sh CORE CORE_COMMIT ASSETS NVCLEAN_KEXT LICENSES OUTDIR
#   CORE          anathema-core for x86_64 macOS, built from CORE_COMMIT (branch agent/nvclean-kit-core: 0.1.x's own
#                 collection code with NVClean on its list, and `firmware`), signed ad hoc
#   ASSETS        the kexts of the release that is installed, without NVClean
#   NVCLEAN_KEXT  built from this commit by ../build.sh with NVC_NO_FIRMWARE=1
#   LICENSES      a folder with LICENSE and the full third-party notices
# Nothing of Apple's and no NVIDIA firmware goes in: the person's PC fetches both.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd); repo=$(cd "$here/../../../../.." && pwd)
core=$1 corec=$2 assets=$3 nv=$4 lic=$5 out=$(cd "$6" && pwd)/anathema-nvidia-test
[ -z "$(git -C "$repo" status --porcelain --untracked-files=no)" ] || { echo "uncommitted changes: the kit names its source commit" >&2; exit 1; }
[ ! -e "$out" ] && [ ! -e "$out.zip" ] || { echo "$out or its zip exists already" >&2; exit 1; }
mkdir -p "$out/assets" "$out/LICENSES"
install -m 755 "$core" "$out/anathema-core"
for k in "$assets"/*.kext; do
    case $(basename "$k") in NVClean.kext | AnathemaRGE.kext) ;; *) cp -R "$k" "$out/assets/" ;; esac
done
cp -R "$nv" "$out/assets/NVClean.kext"
for i in "$out"/assets/*.kext/Contents/Info.plist; do
    grep -q '<string>net\.summyt\.anathema\.' "$i" || { echo "$i is not one of our kexts" >&2; exit 1; }
done
# the firmware is 18 and 56 MB: no build with it inside is small
[ "$(wc -c <"$out/assets/NVClean.kext/Contents/MacOS/NVClean")" -lt 25000000 ] || { echo "NVClean.kext is too large: firmware inside?" >&2; exit 1; }
cp "$lic"/* "$here/NVIDIA-SOURCE.txt" "$out/LICENSES/"
install -m 755 "$here/try-nvidia.sh" "$out/try-nvidia.sh"
driver=$(git -C "$repo" rev-parse HEAD)
sed -e "s/@@DRIVER@@/$driver/" -e "s/@@CORE@@/$corec/" -e 's/$/\r/' "$here/README.txt" >"$out/README.txt"   # CRLF for Notepad
echo "driver ${driver:0:12}, collection ${corec:0:12}" >"$out/VERSION"
if LEAK=$(grep -raliE '/home/|/Users/[a-z]|'"$(id -un)" "$out"); then
    # the script and the licences name such paths themselves; everything else must not
    LEAK=$(echo "$LEAK" | grep -v -e /try-nvidia.sh -e /LICENSES/ || true); [ -z "$LEAK" ] || { echo "paths or names of ours in: $LEAK" >&2; exit 1; }
fi
(cd "$out" && find . -type f ! -name SHA256SUMS | LC_ALL=C sort | xargs shasum -a 256 >../sums && mv ../sums SHA256SUMS)
(cd "$out/.." && zip -qrX9 anathema-nvidia-test.zip anathema-nvidia-test)
ls -l "$out.zip"; shasum -a 256 "$out.zip"
