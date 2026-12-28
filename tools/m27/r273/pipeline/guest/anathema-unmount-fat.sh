#!/bin/sh
# Installed as /usr/libexec/mantashutdownhelper: the program launchd runs, and waits for, before it stops anything.
# FAT and exFAT volumes are served by programs (FSKit). The one behind a mounted volume doesn't leave when launchd stops
# it: 5 s of waiting, then SIGKILL, and the volume stays marked as not cleanly removed. So the volumes go first.
# Never by force: a volume in use, or one that isn't written out after 20 s, stays as it is and launchd goes on as before.
export PATH=/usr/bin:/bin:/usr/sbin:/sbin
mount | while read -r dev on rest; do
    case ${rest##* (} in msdos,* | exfat,*) ;; *) continue ;; esac
    timeout -k 1 20 umount "$dev" > /dev/null 2>&1
    echo "anathema: unmounted $dev before the shutdown: $?" > /dev/console
done
exit 0
