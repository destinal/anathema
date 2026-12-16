#!/usr/bin/env bash
# Step 92 (opt-in, Linux host): QEMU test machines from the installed tree, ready for 91-headless-vm.sh.
#   92-vm-images.sh headless      no WindowServer/loginwindow: a root shell over adb and nothing else on screen
#   92-vm-images.sh desktop       the full desktop with auto-login, and the same adb
#   92-vm-images.sh both
# Each machine is $DEBDIR/$NAME-<kind>.target.qcow2 + $DEBDIR/$NAME-<kind>.stick.img. Both kinds carry what
# m27-apply puts in every image (crash reports, coreaudiod fix, no lock screen at auto-login, anathema-bootfix: Data
# stand-in volume for Spotlight, dyld cache link) plus the boot marker and nocry-adbd on two endpoints: the VirtIO
# console /dev/cu.adb and tcp port 5555 on every interface, for adb over Ethernet.
# NO AUTHENTICATION: whoever reaches either endpoint is root in the guest. 91-headless-vm.sh keeps both on the
# host's loopback; do not bridge such a machine to a network you do not trust.
#
#   inputs : TREE + TREE.meta.json   the tree 81-install-host.sh made with KEEP_TREE=1 (default $WORK/tree273);
#                                    it is not changed: the work is done on a copy (reflink where the fs has it)
#            ADBD                    nocry-adbd (tools/m27/adbd/build.sh; default $WORK/adbd/nocry-adbd)
#            ADBD_ON                 its endpoints (default /dev/cu.adb,0.0.0.0:5555)
#            AOT_OVERLAY             optional tar of rebuilt binaries (paths from /) laid over the copy first, for
#                                    m27aot fixes newer than the tree
#            $WORK/stick/stick.img   the stick, built here when missing: 70-stick-portable.sh with M27_HEADLESS=1
#                                    M27_NET=1 (serial + VirtIO kexts, Ethernet); REBUILD_STICK=1 builds it again
#            M27_VULKAN              opt-in, Vulkan in the image: venus (the host's GPU through virtio-gpu 3D: QEMU
#                                    virtio-vga-gl,venus=on and a stick with M27_FB=1), lavapipe (on the processor, any
#                                    machine) or all. tools/m27/virtio3d/build-vulkan.sh's package, built into
#                                    $WORK/vulkan (SDK= as for the stick) unless VULKAN_PKG names a built one (.tar.gz);
#                                    it goes to /Library/Anathema/Vulkan and /usr/local/{lib,share/vulkan}, root-owned.
#                                    lavapipe's JIT needs writable-then-executable memory: fine for ordinary apps, a
#                                    hardened-runtime app needs com.apple.security.cs.allow-unsigned-executable-memory
#   outputs: the two files per kind above, and $DEBDIR/$NAME-<kind>.uuid; FORCE=1 replaces existing ones
# Then, for example (VIRTIO=1 needs the QEMU of tools/qemu/ax200/build.sh, see 91-headless-vm.sh):
#   NAME=$NAME-desktop VIRTIO=1 DESKTOP=1 QEMU=~/anathema-qemu/build/qemu-system-x86_64 ./91-headless-vm.sh start
set -euo pipefail
. "$(dirname "$0")/config.sh"
[ "$DEB" = local ] || die "92-vm-images.sh runs on this machine only (DEB=local)"
case "${1:-}" in headless|desktop) KINDS=$1 ;; both) KINDS="headless desktop" ;; *) echo "usage: $0 headless|desktop|both" >&2; exit 2 ;; esac
for t in qemu-img mcopy mtype python3; do command -v $t >/dev/null || die "missing tool: $t"; done
AM=$(media_bin)
TREE=${TREE:-$WORK/tree273}; META=${META:-$TREE.meta.json}
ADBD=${ADBD:-$WORK/adbd/nocry-adbd}; ADBD_ON=${ADBD_ON:-/dev/cu.adb,0.0.0.0:5555}
[ -d "$TREE/System" ] && [ -f "$META" ] || die "no tree at $TREE with $META (81-install-host.sh with KEEP_TREE=1; TREE=, META=)"
[ -f "$ADBD" ] || die "no nocry-adbd at $ADBD (tools/m27/adbd/build.sh, or ADBD=path)"
[ -z "${AOT_OVERLAY:-}" ] || [ -f "$AOT_OVERLAY" ] || die "AOT_OVERLAY=$AOT_OVERLAY: no such file"
if [ ! -f "$WORK/stick/stick.img" ] || [ "${REBUILD_STICK:-}" = 1 ]; then
  log "stick (70-stick-portable.sh, M27_HEADLESS=1 M27_NET=1${M27_VULKAN:+ M27_VULKAN=$M27_VULKAN})"
  M27_HEADLESS=1 M27_NET=1 "$P/70-stick-portable.sh"
fi
# M27_VULKAN: the package once, as a plain tar of the paths it adds (not / or /Library, which the tree has)
VKTAR=
if [ -n "${M27_VULKAN:-}" ]; then
  case $M27_VULKAN in venus) VKD=venus ;; lavapipe) VKD=lavapipe ;; all) VKD="venus lavapipe" ;;
    *) die "M27_VULKAN=$M27_VULKAN: venus, lavapipe or all" ;; esac
  PKG=${VULKAN_PKG:-}
  if [ -z "$PKG" ]; then
    log "Vulkan ($VKD): tools/m27/virtio3d/build-vulkan.sh"
    DRIVERS="$VKD" OUT=$WORK/vulkan bash "$M27T/virtio3d/build-vulkan.sh" >"$WORK/vulkan.log" 2>&1 \
      || { tail -20 "$WORK/vulkan.log" >&2; die "build-vulkan.sh failed (log: $WORK/vulkan.log)"; }
    PKG=$WORK/vulkan/anathema-vulkan-macos-x86_64.tar.gz
  fi
  [ -f "$PKG" ] || die "no Vulkan package at $PKG"
  X=$(mktemp -d "$WORK/vk92.XXXXXX"); tar -xzf "$PKG" -C "$X"
  [ -d "$X/Library/Anathema/Vulkan/lib" ] || die "$PKG is not build-vulkan.sh's package"
  for d in $VKD; do f=lvp; [ "$d" = venus ] && f=venus
    [ -f "$X/Library/Anathema/Vulkan/icd.d/anathema_${f}_icd.x86_64.json" ] || die "$PKG has no $d driver (M27_VULKAN=$M27_VULKAN)"
  done
  VKTAR=$WORK/vulkan-image.tar
  tar -C "$X" --owner=0 --group=0 --numeric-owner -cf "$VKTAR" Library/Anathema usr/local/lib usr/local/share
  rm -rf "$X"
fi
export MTOOLS_SKIP_CHECK=1
for K in $KINDS; do
  N=$NAME-$K; OUT=$DEBDIR/$N.target.qcow2
  [ -e "$OUT" ] && [ "${FORCE:-}" != 1 ] && die "$OUT exists (FORCE=1 to replace it)"
  T=$WORK/vm-$K.tree; rm -rf "$T" "$T.meta.json"
  log "$K: copy of the tree"
  cp -a --reflink=auto "$TREE" "$T"; cp "$META" "$T.meta.json"
  if [ -n "${AOT_OVERLAY:-}" ]; then log "$K: rebuilt binaries from $AOT_OVERLAY"; tar -xf "$AOT_OVERLAY" -C "$T" --no-same-owner; fi
  "$AM" m27-vm "$T" --kind "$K" --meta "$T.meta.json" --adbd "$ADBD" --adbd-on "$ADBD_ON"
  if [ -n "$VKTAR" ]; then log "$K: Vulkan ($M27_VULKAN)"; "$AM" m27-untar "$VKTAR" --out "$T" --meta "$T.meta.json"; fi
  UUID=$(python3 -c 'import uuid; print(str(uuid.uuid4()).upper())')
  log "$K: mkfs, volume UUID $UUID"
  rm -f "$DEBDIR/$N.container.img"
  "$AM" apfs-mkfs "$DEBDIR/$N.container.img" --name M27 --uuid "$UUID" --from-dir "$T" --meta "$T.meta.json"
  rm -rf "$T" "$T.meta.json"
  echo "$UUID" > "$DEBDIR/$N.uuid"; echo "$UUID" > "$WORK/target_uuid"
  NAME=$N FORCE=1 DELETE_CONTAINER=1 "$P/82-disk-host.sh"
  # the stick with this volume's UUID as boot-uuid (a wrong one waits for ever at "Still waiting for root device")
  cp "$WORK/stick/stick.img" "$DEBDIR/$N.stick.img"
  X=$(mktemp "$WORK/x92.XXXXXX")
  mtype -i "$DEBDIR/$N.stick.img" ::/anathema/xargs.txt | sed -E "s/boot-uuid=[0-9A-Fa-f-]+/boot-uuid=$UUID/" | tr -d '\n' > "$X"
  grep -q "boot-uuid=$UUID" "$X" || die "no boot-uuid in the stick's xargs.txt"
  mcopy -o -i "$DEBDIR/$N.stick.img" "$X" ::/anathema/xargs.txt; rm -f "$X"
  log "$K: done. Start it with:  NAME=$N VIRTIO=1$([ "$K" = desktop ] && echo ' DESKTOP=1') QEMU=<patched qemu> $P/91-headless-vm.sh start"
done
