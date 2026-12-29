#!/bin/sh
# Installed as /usr/libexec/mantashutdownhelper: the program launchd runs, and waits for, before it stops anything.
# FAT and exFAT volumes are served by programs (FSKit). The one behind a mounted volume doesn't leave when launchd stops
# it: 5 s of waiting, then SIGKILL, and the volume stays marked as not cleanly removed. So the volumes go first.
# diskutil, not umount: Spotlight keeps every volume open and lets go only when Disk Arbitration asks it to.
# Never by force: a volume with open files, or one that isn't done in 10 s, stays as it is and launchd goes on as before.
export PATH=/usr/bin:/bin:/usr/sbin:/sbin
mount | {
    while read -r dev on rest; do
        case ${rest##* (} in msdos,* | exfat,*) ;; *) continue ;; esac
        (
            timeout -k 1 10 diskutil unmount "$dev" > /dev/null 2>&1
            echo "anathema: unmounted $dev before the shutdown: $?" > /dev/console
        ) &
    done
    wait
}
exit 0
