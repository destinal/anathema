#!/bin/bash
# Repack a dedicated debootstrap tree without using loop devices or writing a disk.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
work=$(realpath "${1:?work dir}")
bundle=$(realpath "${2:?bundle dir}")
root=$work/root
[ "$work" != / ] && [ -d "$root/usr/lib/live/boot" ] && [ ! -L "$root" ] && [ ! -e "$root/proc/self" ] ||
    { echo "expected an unmounted Debian live build tree" >&2; exit 1; }
# The bundle is the release tarball of the Linux core: anathema-core, assets/ and LICENSES/. The core checks its own
# runtime objects against assets/rt/rt.manifest.
tmp=$(mktemp -d "$work/bundle.XXXXXX")
case "$bundle" in
    *.tar.gz) tar -xzf "$bundle" -C "$tmp" --strip-components=1 ;;
    *) echo "give the bundle as anathema-beta1-linux-x86_64.tar.gz" >&2; exit 1 ;;
esac
bundle=$tmp
# No build machine user name and no home directory path may be in the bundle (core, m27aot, loader, kexts, apps, runtime).
bash "$here/leakcheck.sh" "$bundle"
for f in anathema-core assets/{m27aot,BOOTX64.EFI,rt/rt.manifest,Anathema{Accel,ACPIPlatform}.kext/Contents/Info.plist}; do
    test -s "$bundle/$f" || { echo "missing $f" >&2; exit 1; }
done
grep -aq 'license-sha256' "$bundle/anathema-core" ||
    { echo "this core cannot bind a download to the reviewed license (needs fetch --license-sha256)" >&2; exit 1; }
dest=$root/opt/anathema
mkdir -p "$dest" "$root/etc/systemd/system/multi-user.target.wants"
cp -a --no-preserve=ownership "$bundle/anathema-core" "$bundle/assets" "$dest/"
[ ! -d "$bundle/LICENSES" ] || cp -a --no-preserve=ownership "$bundle/LICENSES" "$dest/"
[ ! -f "$bundle/BUILD-INFO.txt" ] || install -m 644 "$bundle/BUILD-INFO.txt" "$dest/"
rm -rf "$tmp"
install -m 755 "$here/installer.py" "$dest/"
install -m 644 "$here/online.service" "$root/etc/systemd/system/"
ln -sfn ../online.service "$root/etc/systemd/system/multi-user.target.wants/online.service"
for service in getty@tty1 serial-getty@ttyS0 NetworkManager-wait-online; do
    ln -sfn /dev/null "$root/etc/systemd/system/$service.service"
done
# Do not ship the builder's identity, DNS config, or package caches.
echo anathema > "$root/etc/hostname"
: > "$root/etc/machine-id"
: > "$root/var/lib/dbus/machine-id"
ln -sfn /run/systemd/resolve/stub-resolv.conf "$root/etc/resolv.conf"
# GPL/LGPL compliance for the Debian parts: every package with its exact version, its licence text and where its source is.
legal=$root/usr/share/anathema/legal
rm -rf "$legal"; mkdir -p "$legal/copyright"
chroot "$root" dpkg-query -W -f='${binary:Package}\t${Version}\t${Architecture}\t${source:Package}\t${source:Version}\n' | sort > "$legal/PACKAGES.txt"
while IFS=$'\t' read -r pkg ver arch src srcver; do
    name=${pkg%%:*}
    for d in "$root/usr/share/doc/$name"; do
        [ -e "$d/copyright" ] && cp -L "$d/copyright" "$legal/copyright/$name" || echo "no copyright file for $name" >&2
    done
done < "$legal/PACKAGES.txt"
cp -aL "$root/usr/share/common-licenses" "$legal/common-licenses"
cut -f4,5 "$legal/PACKAGES.txt" | sort -u | awk -F'\t' '{printf "%s %s https://snapshot.debian.org/package/%s/%s/\n", $1, $2, $1, $2}' > "$legal/SOURCES.txt"
cat > "$legal/SOURCE-OFFER.txt" <<OFFER
Anathema online installer: licences and source for the Debian packages in this image

This image is a Debian 13 (trixie) live system. PACKAGES.txt lists every installed package with its exact version
(package, version, architecture, source package, source version). copyright/ holds each package's licence text exactly as
Debian ships it, and common-licenses/ the licence texts they refer to. Many of the packages, the Linux kernel among them,
are free software under the GPL, LGPL and similar licences.

Source code: for every source package and version in SOURCES.txt the complete source is on Debian's archive snapshot at
the address on the same line (https://snapshot.debian.org/package/SOURCE/VERSION/). It stays there unchanged. These
packages are not modified: they are Debian's binaries as installed by debootstrap. If you cannot reach the snapshot,
write to the project at https://github.com/summythq/anathema (an issue is enough) and we will send you the source on
physical media or by download, for three years from the date of this image, for the cost of doing so.

The Anathema programs under /opt/anathema (anathema-core, m27aot, the runtime objects, the loader and the drivers)
are built from https://github.com/summythq/anathema at the revision named in /opt/anathema/BUILD-INFO.txt; their licences
are in /opt/anathema/LICENSES.

Some firmware files in /lib/firmware are not free software but may be redistributed; their licence texts are in the
copyright file of the firmware package that carries them.
OFFER
cp "$root/opt/anathema/BUILD-INFO.txt" "$legal/BUILD-INFO.txt" 2>/dev/null || true
chroot "$root" /usr/bin/clang-19 --version
chroot "$root" /usr/bin/python3 -B /opt/anathema/installer.py --check-assets
# the core asks m27aot for its Cranelift backend by default; a bundle built without that feature would only fail on
# the user's PC, at the first program
chroot "$root" /opt/anathema/assets/m27aot --backends | grep -qx cranelift ||
    { echo "the bundle's m27aot has no cranelift backend (build it with --features cranelift)" >&2; exit 1; }
# a runtime older than m27aot passes every step up to here, and then the installed disk panics at launchd
chroot "$root" /opt/anathema/assets/m27aot --check-rt /opt/anathema/assets/rt ||
    { echo "the bundle's assets/rt does not go with its m27aot: build both from the same commit (the rt on a Mac, tools/m27/rt-manifest.sh)" >&2; exit 1; }

# The image carries the builder's name nowhere in what we add or configure. Debian's own files (/usr, /lib) are theirs: a
# name like ours can appear in a vendor database or a header there.
LEAK_NAMES_ONLY=1 bash "$here/leakcheck.sh" "$root/opt" "$root/etc" "$root/root" "$root/home" "$root/srv" "$root/usr/local" "$root/usr/share/anathema"
rm -rf "$work/legal" && mkdir -p "$work/legal" && cp -a "$legal"/. "$work/legal/"
tar -C "$work" -czf "$work/anathema-online-legal.tar.gz" legal
mksquashfs "$root" "$work/filesystem.squashfs" -noappend -no-progress -comp zstd -processors 4 \
    -e boot var/cache/apt var/lib/apt/lists var/log var/lib/systemd/random-seed usr/share/doc usr/share/man
grub-mkstandalone -O x86_64-efi --locales="" --fonts="" \
    --modules="part_gpt fat search search_fs_file linux chain normal serial" \
    -o "$work/BOOTX64.EFI" "boot/grub/grub.cfg=$here/grub.cfg"

# Leave slack on nominal 2 GB devices. Build FAT in a file to avoid probing any host drives.
img=$work/anathema-online.img
[ ! -e "$img" ] && [ ! -L "$img" ] || { echo "output already exists" >&2; exit 1; }
truncate -s 1536M "$img"
sgdisk -n 1:2048:+1534M -t 1:ef00 -c 1:ANATHEMA "$img"
fat=$img@@1048576
mformat -i "$fat" -F -T $((1534*2048)) -H 2048 -v ANATHEMA ::
mmd -i "$fat" ::EFI ::EFI/BOOT ::live
mcopy -i "$fat" "$work/BOOTX64.EFI" ::EFI/BOOT/
mcopy -i "$fat" "$root"/boot/vmlinuz-* ::live/vmlinuz
mcopy -i "$fat" "$root"/boot/initrd.img-* ::live/initrd.img
mcopy -i "$fat" "$work/filesystem.squashfs" ::live/
mmd -i "$fat" ::legal ::legal/copyright
mcopy -i "$fat" "$legal"/PACKAGES.txt "$legal"/SOURCES.txt "$legal"/SOURCE-OFFER.txt ::legal/
mcopy -i "$fat" "$legal"/copyright/* ::legal/copyright/
sgdisk -v "$img"
(cd "$work"; sha256sum anathema-online.img | tee anathema-online.img.sha256)
