#!/bin/sh
# anathema-datavol: mounts the stand-in Data volume. Exit status 0: it is mounted.
#
# 27's mds takes / as the boot volume only when /System/Volumes/Data is another filesystem, and aborts otherwise. The
# stand-in is an empty volume named AnxData in the root container, not the real System/Data volume group.
#
# It is mounted beside that path, and the path is a link to it. Mounted at the path itself, Finder takes it for the
# volume the home folders are on, finds them on another one and offers only to delete files at once, not to move them to
# the Trash. Through the link mds still sees another filesystem, and Finder uses ~/.Trash.
#
# Run twice per boot: with "early" from the init_featureflags wrapper, a launchd boot task, so before any daemon is
# there to ask, and by anathema-bootfix in case that did not work.
#
# Only ever in the container / is in. Other drives can hold APFS containers (a Mac's) and AnxData volumes (another
# Anathema), in any order, so neither a place in a list nor the name says which one is ours. When that is not
# certain nothing is changed: no Spotlight is better than a change to somebody else's drive.
PATH=/usr/bin:/bin:/usr/sbin:/sbin
say() { echo "anathema-datavol: $*" > /dev/console; }
V=/System/Volumes
L=$V/Data
M=$V/AnxData
vols() { # "disk1s5 UUID name", one line for each APFS volume of every drive
	ioreg -r -d 1 -c AppleAPFSVolume -l -w 0 | awk '
		function out() { if (d != "") print d, (u == "" ? "-" : u), n; d = u = "" }
		/^[ |]*\+-o / { out(); sub(/^[ |]*\+-o /, ""); sub(/(@[0-9A-Fa-f]+)? +<class .*/, ""); n = $0; next }
		/^[ |]*"BSD Name" = "/ { split($0, f, "\""); d = f[4] }
		/^[ |]*"UUID" = "/ { split($0, f, "\""); u = f[4] }
		END { out() }'
}
ours() { vols | awk -v c="$C" '$3 == "AnxData" && NF == 3 && $1 ~ ("^" c "s[0-9]+$") { print $1 }'; }

# the container by the device mounted at /, and that volume must have the UUID the loader told the kernel to boot
R=$(mount | sed -n 's|^/dev/\(disk[0-9]*s[0-9]*\) on / (apfs.*|\1|p')
C=${R%s*}
B=$(sysctl -n kern.bootuuid 2>/dev/null)
[ -n "$R" ] && [ -n "$B" ] &&
	[ "$(vols | awk -v r="$R" -v b="$B" '$1 == r && toupper($2) == toupper(b) { n++ } END { print n+0 }')" = 1 ] || {
	say "not certain which container / is in (device '$R', boot volume '$B'): changed nothing, no Data stand-in volume"
	exit 1; }
for D in $(vols | awk -v c="$C" '$3 == "AnxData" && NF == 3 && $1 !~ ("^" c "s[0-9]+$") { print $1 }'); do
	say "left $D alone: an AnxData volume, but not in the container of / ($C)"
done

# older versions listed the volume in fstab. An install copied from a stick still names the stick's volume there, and
# diskarbitrationd would mount that one here. Nothing needs the line: the mount below goes by device.
for P in $L $M; do
	if awk -v m=$P '$2 == m { f = 1 } END { exit !f }' /etc/fstab 2>/dev/null; then
		awk -v m=$P '$2 != m' /etc/fstab > /etc/fstab.new && mv -f /etc/fstab.new /etc/fstab && say "removed the fstab line for $P"
	fi
	at=$(mount | sed -n "s|^/dev/\(disk[0-9s]*\) on $P (.*|\1|p" | tail -1)
	case $at in
	'') ;;
	"${C}"s*) exit 0 ;;
	*)	# only such an fstab line puts it there
		umount $P >/dev/null 2>&1 || { say "$at at $P is not in $C and is busy; gone after a restart"; exit 1; }
		say "unmounted $at from $P: not in $C" ;;
	esac
done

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
# the path is a folder on a new system and where an older version mounted the volume. What a start without the volume
# left in there is kept beside it. A folder that can't be moved gets the mount itself, as before.
if [ ! -L $L ]; then
	[ ! -d $L ] || rmdir $L 2>/dev/null || { K=$L.$(date +%s); mv $L $K && say "$L was not empty, kept as $K"; }
	[ -e $L ] || ln -s AnxData $L
fi
[ "$(readlink $L)" = AnxData ] || { say "$L could not be made a link: the Trash will not work"; M=$L; }
mount_apfs -o nobrowse "/dev/$D" $M
mount | grep -q "^/dev/$D on $M (apfs" || { say "could not mount $D at $M"; exit 1; }
say "mounted $D at $M${1:+ ($1)}"
# an mds that is already there has asked too soon: launchd starts it again (kickstart -k is refused for Apple's own services)
[ "$1" = early ] || killall mds >/dev/null 2>&1
