#!/bin/bash
# Collects what goes out next to a published installer image: licence texts and the matching sources of the
# programs the image aggregates, and the notices of what is compiled into our own programs.
#
#   source-offer.sh OUT --br DIR --br-out DIR --bundle BUNDLE.tar.gz [--src REPO]
#
# OUT       a folder that does not exist yet
# --br      the Buildroot source folder the image was built with; its release archive must lie beside it in
#           dl/ of the work folder, or be named with --br-archive
# --br-out  Buildroot's output folder, after `make legal-info` (legal-info/ is read from it)
# --bundle  the core bundle the image's engine came from (its LICENSES are copied, marked as the bundle's)
#
# Needs the network for three things, each checked against a pinned hash or a lock file: the toolchain's gcc and
# musl sources with Bootlin's patches, and the source of the ath9k_htc firmware.
#
# Left out, and why: linux-firmware's release archive (642 MB; it is firmware in the form its makers publish,
# named with its release, its download address and its hash in firmware/README.txt; the files under the GPL that
# are in the image have their sources here), the prebuilt toolchain itself (not a source; its sources are here),
# and the sources of Buildroot's host tools (they build the image and are not in it).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
o=${1:?usage: source-offer.sh OUT --br DIR --br-out DIR --bundle BUNDLE.tar.gz [--src REPO] [--br-archive FILE]}
shift
br= out= bundle= brtar= src=$(cd "$here/../../../.." && pwd)
while [ $# -gt 0 ]; do
	case $1 in
	--br) br=$(realpath "$2"); shift 2 ;;
	--br-out) out=$(realpath "$2"); shift 2 ;;
	--bundle) bundle=$(realpath "$2"); shift 2 ;;
	--br-archive) brtar=$(realpath "$2"); shift 2 ;;
	--src) src=$(realpath "$2"); shift 2 ;;
	*) echo "source-offer.sh: unknown option $1" >&2; exit 2 ;;
	esac
done
L=$out/legal-info
[ -f "$L/manifest.csv" ] || { echo "source-offer.sh: run 'make legal-info' first" >&2; exit 2; }
[ -f "$bundle" ] && [ -d "$br/package" ] || { echo "source-offer.sh: --br and --bundle are needed" >&2; exit 2; }
[ ! -e "$o" ] || { echo "source-offer.sh: $o exists; give a folder that does not" >&2; exit 2; }
BR_VERSION=$(sed -n 's/^BR_VERSION=//p' "$here/build.sh")
BR_SHA256=$(sed -n 's/^BR_SHA256=//p' "$here/build.sh")
[ -n "$brtar" ] || brtar=$(dirname "$br")/../dl/buildroot-$BR_VERSION.tar.xz
echo "$BR_SHA256  $brtar" | sha256sum -c --quiet -
mkdir -p "$o"
o=$(realpath "$o")
get() { curl -sSL --fail -A curl -m 900 -o "$2" "$1"; }

# 1. what Buildroot built: licence texts, source archives and the patches applied to them
mkdir -p "$o/buildroot"
cp "$brtar" "$o/buildroot/"
cp "$L/manifest.csv" "$L/README" "$o/buildroot/"
cp -a "$L/licenses" "$o/licenses"
mkdir "$o/sources"
for d in "$L"/sources/*; do
	case $(basename "$d") in linux-firmware-*|toolchain-external-*) continue ;; esac
	cp -a "$d" "$o/sources/"
done
# our side of the Buildroot build: the configuration, the kernel fragments, our packages, the overlay
(cd "$src" && git archive --format=tar --prefix=anathema-image-folder/ HEAD:tools/m27/gui/image) | tar -x -C "$o/buildroot"
mkdir "$o/kernel"
cp "$(ls -d "$out"/build/linux-[0-9]*)/.config" "$o/kernel/config"
cp "$(ls -d "$out"/build/busybox-[0-9]*)/.config" "$o/kernel/busybox-config"

# 2. the toolchain: Bootlin's prebuilt one; gcc's and musl's libraries are in the image
T=$(ls "$L"/sources/toolchain-external-*/*.tar.xz)
mkdir -p "$o/toolchain"
top=$(basename "$T" .tar.xz)
tar -xJf "$T" -C "$o/toolchain" --strip-components=1 "$top/README.txt" "$top/summary.csv" "$top/buildroot.config"
gccv=$(sed -n 's/^ *gcc *version *//p' "$o/toolchain/README.txt")
muslv=$(sed -n 's/^ *musl *version *//p' "$o/toolchain/README.txt")
B=https://toolchains.bootlin.com/downloads/releases/sources
for d in "gcc-final-$gccv" "musl-$muslv"; do
	mkdir "$o/toolchain/$d"
	for f in $(curl -sSL --fail -A curl -m 60 "$B/$d/" | grep -oE 'href="[^"?/][^"]*"' | cut -d'"' -f2); do
		case $f in */*|*..*) continue ;; esac
		get "$B/$d/$f" "$o/toolchain/$d/$f"
	done
done
want=$(grep -A1 "gcc-$gccv/sha512.sum" "$br/package/gcc/gcc.hash" | sed -n 's/^sha512  \([0-9a-f]*\) .*/\1/p')
[ -n "$want" ] && [ "$(sha512sum "$o/toolchain/gcc-final-$gccv/gcc-$gccv.tar.xz" | cut -d' ' -f1)" = "$want" ] || { echo "source-offer.sh: gcc-$gccv.tar.xz is not the archive Buildroot pins" >&2; exit 1; }
want=$(sed -n "s/^sha256  \([0-9a-f]*\)  musl-$muslv.tar.gz/\1/p" "$br/package/musl/musl.hash")
[ -n "$want" ] && [ "$(sha256sum "$o/toolchain/musl-$muslv/musl-$muslv.tar.gz" | cut -d' ' -f1)" = "$want" ] || { echo "source-offer.sh: musl-$muslv.tar.gz is not the archive Buildroot pins" >&2; exit 1; }
mkdir "$o/licenses/toolchain-gcc-$gccv" "$o/licenses/toolchain-musl-$muslv"
tar -xJf "$o/toolchain/gcc-final-$gccv/gcc-$gccv.tar.xz" -C "$o/licenses/toolchain-gcc-$gccv" --strip-components=1 \
	"gcc-$gccv/COPYING" "gcc-$gccv/COPYING3" "gcc-$gccv/COPYING.LIB" "gcc-$gccv/COPYING3.LIB" "gcc-$gccv/COPYING.RUNTIME"
tar -xzf "$o/toolchain/musl-$muslv/musl-$muslv.tar.gz" -C "$o/licenses/toolchain-musl-$muslv" --strip-components=1 "musl-$muslv/COPYRIGHT"

# 3. firmware: licence texts of everything in linux-firmware, and the sources of the files under the GPL
F=$(ls -d "$out"/build/linux-firmware-*)
FT=$(ls "$L"/sources/linux-firmware-*/*.tar.xz)
mkdir -p "$o/firmware/licenses" "$o/firmware/sources"
cp "$F/WHENCE" "$F/LICENSE" "$o/firmware/licenses/"
cp "$F"/LICENSES/* "$o/firmware/licenses/"
cp -a "$F/cis/src" "$o/firmware/sources/cis-src"
cp "$F/cis/Makefile" "$o/firmware/sources/cis-Makefile"
mkdir "$o/firmware/sources/isci"
find "$F/isci" -maxdepth 1 -type f ! -name '*.bin' -exec cp {} "$o/firmware/sources/isci/" \;
# ath9k_htc 1.4.0 is free software built from this tree (WHENCE names it)
get https://github.com/qca/open-ath9k-htc-firmware/archive/refs/tags/1.4.0.tar.gz "$o/firmware/sources/open-ath9k-htc-firmware-1.4.0.tar.gz"
# GitHub makes this archive from the tag; the hash is what two downloads gave on 2026-12-19
echo "1afb7f7c03b215a36ddef9d6218d67708402ed5c811118bd35499e4eef2cc46f  $o/firmware/sources/open-ath9k-htc-firmware-1.4.0.tar.gz" | sha256sum -c --quiet -
fwv=$(basename "$F" | sed 's/linux-firmware-//')
cat > "$o/firmware/README.txt" <<TXT
The firmware in the image and in its Wi-Fi pack comes from linux-firmware, release $fwv:
  https://cdn.kernel.org/pub/linux/kernel/firmware/$(basename "$FT")
  sha256 $(sha256sum "$FT" | cut -d' ' -f1)
(the git tree: https://git.kernel.org/pub/scm/linux/kernel/git/firmware/linux-firmware.git, tag $fwv),
plus the single files named in buildroot/anathema-image-folder/board/firmware-extra.txt, each from that git tree
at the commit given there. board/firmware.py chooses the files. That release archive is not repeated here: it is
673 MB of firmware in the form its makers publish it.

licenses/ holds every licence text of that release and WHENCE, which says which text covers which file.

sources/ holds the sources of the files in the image that WHENCE puts under the GPL or calls free software:
the PCMCIA CIS files (cis-src), the isci parameter blob (isci) and ath9k_htc (open-ath9k-htc-firmware 1.4.0,
https://github.com/qca/open-ath9k-htc-firmware).

Five files that WHENCE marks as GPL "but no source visible" are NOT in the image, because no source for them
is published: adaptec/starfire_rx.bin, adaptec/starfire_tx.bin, cxgb3/t3b_psram-1.1.0.bin,
cxgb3/t3c_psram-1.1.0.bin, cxgb3/t3fw-7.12.0.bin. The Adaptec Starfire and Chelsio T3 wired adapters
therefore have no firmware in this image.
TXT

# 4. our own programs: the crates compiled into the installer and the stub, with their texts
mkdir "$o/rust"
python3 "$here/installer-notices.py" "$src" "$o/rust/INSTALLER_CRATES.txt" > /dev/null
# MPL-2.0 asks for the source of the file it covers: the ucs2 crate, unmodified, as the lock file pins it
ucs=$(grep -A2 '^name = "ucs2"' "$src/tools/m27/gui/stub/Cargo.lock" | sed -n 's/^version = "\(.*\)"/\1/p')
sum=$(grep -A3 '^name = "ucs2"' "$src/tools/m27/gui/stub/Cargo.lock" | sed -n 's/^checksum = "\(.*\)"/\1/p')
get "https://static.crates.io/crates/ucs2/ucs2-$ucs.crate" "$o/rust/ucs2-$ucs.crate"
[ "$(sha256sum "$o/rust/ucs2-$ucs.crate" | cut -d' ' -f1)" = "$sum" ] || { echo "source-offer.sh: ucs2-$ucs.crate is not the crate the lock file pins" >&2; exit 1; }
cp "$src/THIRD_PARTY.md" "$src/LICENSE" "$o/rust/" 2>/dev/null || cp "$src/THIRD_PARTY.md" "$o/rust/"

# 5. the engine's notices, as its bundle ships them (made by the bundle's builders, not by this script)
mkdir "$o/engine-bundle-notices"
tar -xzf "$bundle" -C "$o/engine-bundle-notices" --strip-components=2 --no-same-owner --wildcards '*/LICENSES/*'
tar -xzOf "$bundle" --wildcards '*/BUILD-INFO.txt' > "$o/engine-bundle-notices/BUILD-INFO.txt"

# 6. the texts for the stick's LICENSES folder (pack-from-bundle.sh --stick-licenses)
mkdir "$o/stick-licenses"
cp "$o/licenses"/linux-*/COPYING "$o/stick-licenses/GPL-2.0-linux-COPYING.txt"
cp "$F/LICENSES/GPL-2.0" "$o/stick-licenses/GPL-2.0.txt"
cp "$F/LICENSES/GPL-3.0-only" "$o/stick-licenses/GPL-3.0.txt"
cp "$o/licenses/toolchain-gcc-$gccv/COPYING.LIB" "$o/stick-licenses/LGPL-2.1.txt"
cp "$o/licenses/toolchain-gcc-$gccv/COPYING.RUNTIME" "$o/stick-licenses/GCC-runtime-exception.txt"
cp "$o/rust/INSTALLER_CRATES.txt" "$o/stick-licenses/INSTALLER_CRATES.txt"
cp "$L/manifest.csv" "$o/stick-licenses/PROGRAMS-AND-LICENCES.csv"

cat > "$o/README.txt" <<TXT
Anathema graphical installer image: licences and sources

The installer image is a small Linux system that carries the Anathema installer. This archive holds the licence
texts of everything in it and the sources of the parts whose licences ask for them (GPL, LGPL, MPL).

buildroot/        Buildroot $BR_VERSION as released (it built the base system), its list of packages with
                  their licences (manifest.csv), and anathema-image-folder/: our configuration, kernel
                  fragments, extra packages and files, as in the Anathema repository at $(git -C "$src" rev-parse HEAD)
licenses/         the licence texts of each package, and of the toolchain's gcc and musl
sources/          each package's source archive as its makers publish it, with the patches Buildroot applied
kernel/           the configuration the Linux kernel and busybox were built with
toolchain/        the prebuilt toolchain's own description (Bootlin), and the sources of gcc and musl with
                  Bootlin's patches; libstdc++ and libgcc (GPL-3.0 with the GCC runtime exception) and musl
                  (MIT) are in the image
firmware/         see firmware/README.txt
rust/             the Rust crates and fonts compiled into the installer and its EFI stub, with their licence
                  texts; the ucs2 crate (MPL-2.0), unmodified; Anathema's own licence and THIRD_PARTY.md
engine-bundle-notices/
                  the notices that come with the engine (anathema-core, m27aot, the loader, the kexts, the
                  apps), exactly as the core bundle ships them; they are that bundle's, not made here
stick-licenses/   the texts that are also on the USB stick image, in its LICENSES folder

Not here: the sources of Buildroot's host tools (they build the image and no part of them is in it). They are
part of Buildroot $BR_VERSION: its package files name each one's download address and hash, and
"make legal-info" collects them (host-sources). Also not here: the prebuilt toolchain's own archive
(toolchain/README.txt says where it is from and how to rebuild it) and linux-firmware's release archive
(firmware/README.txt).

To rebuild the image: tools/m27/gui/image/build.sh and pack-from-bundle.sh in the Anathema repository.
Anathema's own code is MIT; its source is the repository: https://github.com/summythq/anathema
TXT
# nothing of the host this was collected on
hits=$(grep -rlF -e "$HOME" "$o" 2>/dev/null | grep -v "^$o/sources/\|^$o/toolchain/.*tar\|^$o/buildroot/buildroot-" || true)
[ -z "$hits" ] || { echo "source-offer.sh: paths of this host are in:" >&2; echo "$hits" >&2; exit 1; }
du -sh "$o" | cut -f1
