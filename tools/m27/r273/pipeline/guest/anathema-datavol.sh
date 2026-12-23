#!/bin/sh
# anathema-datavol: mounts the stand-in Data volume, and early the volume for Spotlight's index. Exit status 0: Data is
# mounted.
#
# 27's mds takes / as the boot volume only when /System/Volumes/Data is another filesystem, and aborts otherwise. The
# stand-in is an empty volume named AnxData in the root container, not the real System/Data volume group.
#
# Run twice per boot: with "early" from the init_featureflags wrapper, a launchd boot task, so before any daemon is
# there to ask, and by anathema-bootfix in case that did not work.
#
# Only ever in the container / is in. Other drives can hold APFS containers (a Mac's) and AnxData volumes (another
# Anathema), in any order, so neither a place in a list nor the name says which one is ours. When that is not
# certain nothing is changed: no Spotlight is better than a change to somebody else's drive.
PATH=/usr/bin:/bin:/usr/sbin:/sbin
say() { echo "anathema-datavol: $*" > /dev/console; }
M=/System/Volumes/Data
vols() { # "disk1s5 UUID name", one line for each APFS volume of every drive
	ioreg -r -d 1 -c AppleAPFSVolume -l -w 0 | awk '
		function out() { if (d != "") print d, (u == "" ? "-" : u), n; d = u = "" }
		/^[ |]*\+-o / { out(); sub(/^[ |]*\+-o /, ""); sub(/(@[0-9A-Fa-f]+)? +<class .*/, ""); n = $0; next }
		/^[ |]*"BSD Name" = "/ { split($0, f, "\""); d = f[4] }
		/^[ |]*"UUID" = "/ { split($0, f, "\""); u = f[4] }
		END { out() }'
}
ours() { vols | awk -v c="$C" -v v="${1:-AnxData}" '$3 == v && NF == 3 && $1 ~ ("^" c "s[0-9]+$") { print $1 }'; }

R=$(mount | sed -n 's|^/dev/\(disk[0-9]*s[0-9]*\) on / (apfs.*|\1|p')
C=${R%s*}

# Spotlight's index has a volume of its own (AnxIndex, at the end of this file) only while macOS counts the drive / is
# on as internal. On any other drive a plain user at the screen may take that volume off and mount it again without
# owners, readable for everybody, and an index holds words out of everybody's files. This asks for what
# diskarbitrationd goes by: the kernel's own word on the drive. No clear answer counts as external.
internal() {
	ioreg -r -c IOBlockStorageDevice -l -w 0 | awk -v r="$R" '
		function out() { if (mine) { n++; if (!loc || rem) bad = 1 } mine = loc = rem = 0 }
		/^\+-o / { out(); top = 1; next }
		/^[ |]*\+-o / { top = 0; next }
		top && /^[ |]*"Protocol Characteristics" = .*"Physical Interconnect Location"="Internal"/ { loc = 1 }
		/^[ |]*"(Removable|Ejectable)" = Yes/ { rem = 1 }
		/^[ |]*"BSD Name" = "/ { split($0, f, "\""); if (f[4] == r) mine = 1 }
		END { out(); exit !(n == 1 && !bad) }'
}
S=/.Spotlight-V100
K=/var/db/anathema-index # the UUID of the volume, from before its first use until it is gone
T=/var/db/anathema-index.mnt
left() { vols | awk -v c="$C" -v u="$(cat $K 2>/dev/null)" '
	$1 ~ ("^" c "s[0-9]+$") && ((NF == 3 && $3 == "AnxIndex") || (length(u) > 1 && $2 == u)) { print $1 }'; }
clear_index() { # DEVICE: nothing is left to read on it
	umount -f "/dev/$1" >/dev/null 2>&1
	mkdir -p $T && chmod 700 $T
	mount_apfs -o nobrowse "/dev/$1" $T || { timeout 10 fsck_apfs -y "/dev/r$1" >/dev/null 2>&1; mount_apfs -o nobrowse "/dev/$1" $T; }
	mount | grep -q "^/dev/$1 on .*/anathema-index.mnt (apfs" || { rmdir $T; return 1; }
	chflags -R 0 $T
	find $T -mindepth 1 -delete || find $T -type f -exec sh -c 'for f; do : > "$f"; done' sh {} +
	n=$(find $T -name .fseventsd -prune -o -type f -size +0c -print) && [ -z "$n" ]; r=$?
	umount $T || umount -f $T
	rmdir $T
	return $r
}
# A start from an external drive: an index volume that an internal one left (the drive went into a USB case, another
# loader, anxinternal=0) is emptied before the first daemon runs, so before anybody can log in or mount it, and deleted
# as soon as diskutil works. The index is on / then, as without the volume.
if ! internal; then
	n=0; while D=$(left); [ -z "$D" ] && [ -e $K ] && [ $n -lt 5 ]; do n=$((n+1)); sleep 1; done
	for D in $D; do
		mount | grep -q "^/dev/$D on $S " && M0=1 || M0=
		if clear_index "$D"; then say "the start drive is external: emptied Spotlight's index volume $D"
		else say "WARNING: the start drive is external and Spotlight's index volume $D could not be emptied"; fi
		[ "$1" = early ] || timeout 60 diskutil apfs deleteVolume "$D" >/dev/null 2>&1
		[ -z "$M0" ] || launchctl kickstart -k system/com.apple.metadata.mds >/dev/null 2>&1
	done
	if [ "$1" != early ] && [ -e $K ]; then
		if [ -z "$(left)" ]; then
			awk -v u="UUID=$(cat $K)" '$1 != u' /etc/fstab > /etc/fstab.new && mv -f /etc/fstab.new /etc/fstab
			rm -f $K; say "deleted Spotlight's index volume"
		else say "could not delete Spotlight's index volume: tried again at the next start"; fi
	fi
	# the empty folder it was mounted on: mds makes its own, with its own rights
	[ "$1" != early ] || rmdir $S 2>/dev/null
	external=1
fi

# the container by the device mounted at /, and that volume must have the UUID the loader told the kernel to boot
B=$(sysctl -n kern.bootuuid 2>/dev/null)
[ -n "$R" ] && [ -n "$B" ] &&
	[ "$(vols | awk -v r="$R" -v b="$B" '$1 == r && toupper($2) == toupper(b) { n++ } END { print n+0 }')" = 1 ] || {
	say "not certain which container / is in (device '$R', boot volume '$B'): changed nothing, no Data stand-in volume"
	exit 1; }
for D in $(vols | awk -v c="$C" '$3 == "AnxData" && NF == 3 && $1 !~ ("^" c "s[0-9]+$") { print $1 }'); do
	say "left $D alone: an AnxData volume, but not in the container of / ($C)"
done

[ "$1" = early ] || rm -rf /.Spotlight-V100.old

# older versions listed the volume in fstab. An install copied from a stick still names the stick's volume there, and
# diskarbitrationd would mount that one here. Nothing needs the line: the mount below goes by device.
if awk -v m=$M '$2 == m { f = 1 } END { exit !f }' /etc/fstab 2>/dev/null; then
	awk -v m=$M '$2 != m' /etc/fstab > /etc/fstab.new && mv -f /etc/fstab.new /etc/fstab && say "removed the fstab line for $M"
fi
at=$(mount | sed -n "s|^/dev/\(disk[0-9s]*\) on $M (.*|\1|p" | tail -1)
case $at in
'') ;;
"${C}"s*) exit 0 ;;
*)	# only such an fstab line puts it there
	umount $M >/dev/null 2>&1 || { say "$at at $M is not in $C and is busy; gone after a restart"; exit 1; }
	say "unmounted $at from $M: not in $C" ;;
esac

# a slow drive's volume may not be listed yet: a second one added here would stop every later start at "more than one"
n=0; while D=$(ours); [ -z "$D" ] && [ $n -lt 3 ]; do n=$((n+1)); sleep 1; done
if [ -z "$D" ]; then
	# early there is no diskarbitrationd yet, which diskutil needs
	if [ "$1" = early ]; then newfs_apfs -A -v AnxData "/dev/$C" >/dev/null 2>&1
	else diskutil apfs addVolume "$C" APFS AnxData -nomount >/dev/null 2>&1; fi
	n=0; while D=$(ours); [ -z "$D" ] && [ $n -lt 5 ]; do n=$((n+1)); sleep 1; done
	[ -n "$D" ] || { say "no Data stand-in volume (could not add one to $C)"; exit 1; }
	say "added Data stand-in volume $D"
fi
[ "$(echo "$D" | wc -l)" -eq 1 ] || { say "more than one AnxData volume in $C: mounted none"; exit 1; }
mount | grep -q "^/dev/$D on " && umount "/dev/$D" >/dev/null 2>&1
mkdir -p $M
mount_apfs "/dev/$D" $M
mount | grep -q "^/dev/$D on $M (apfs" || { say "could not mount $D at $M"; exit 1; }
say "mounted $D at $M${1:+ ($1)}"
# an mds that is already there has asked too soon
[ "$1" = early ] || { launchctl kickstart -k system/com.apple.metadata.mds >/dev/null 2>&1; exit 0; }

# Spotlight's index of /. mds never writes the settings file in /.Spotlight-V100 while that folder lies on the volume
# mounted at / itself, so it did not find its index again and built a new one at every start (about 110 MB each, never
# removed). It accepts a volume of its own there. Only before mds runs; without it everything is as it was.
[ -z "$external" ] || { say "the start drive is external: left Spotlight's index on /"; exit 0; }
n=0; while D=$(ours AnxIndex); [ -z "$D" ] && [ $n -lt 3 ]; do n=$((n+1)); sleep 1; done
if [ -z "$D" ]; then
	newfs_apfs -A -v AnxIndex "/dev/$C" >/dev/null 2>&1
	n=0; while D=$(ours AnxIndex); [ -z "$D" ] && [ $n -lt 5 ]; do n=$((n+1)); sleep 1; done
fi
[ "$(echo "$D" | wc -l)" -eq 1 ] && [ -n "$D" ] || { say "no volume for Spotlight's index, or more than one: left it on /"; exit 0; }
# diskarbitrationd never mounts it by itself, where it would be in everybody's way
U=$(vols | awk -v d="$D" '$1 == d { print $2 }')
echo "$U" > $K
grep -q "^UUID=$U none " /etc/fstab 2>/dev/null || echo "UUID=$U none apfs rw,noauto" >> /etc/fstab
# the indexes that were left on /: put aside here, which is quick, and removed later in the start (anathema-bootfix)
[ -d $S/Store-V2 ] && [ ! -e $S.old ] && mv $S $S.old
mkdir -p $S
mount_apfs -o nobrowse "/dev/$D" $S
# root and mds only, as macOS has it (308 is _mds_stores)
if mount | grep -q "^/dev/$D on $S (apfs" && chown 0:308 $S && chmod 710 $S; then
	say "mounted $D at $S"
else
	umount $S >/dev/null 2>&1
	rmdir $S && [ -d $S.old ] && mv $S.old $S
	say "could not mount $D at $S: left Spotlight's index on /"
fi
exit 0
