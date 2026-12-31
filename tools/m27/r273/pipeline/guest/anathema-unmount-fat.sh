#!/bin/sh
# Installed as /usr/libexec/mantashutdownhelper: the program launchd runs, and waits for, before it stops anything.
# FAT and exFAT volumes are served by programs (FSKit). The one behind a mounted volume doesn't leave when launchd stops
# it: 5 s of waiting, then SIGKILL, and the volume stays marked as not cleanly removed. So the volumes go first.
# diskutil, not umount: Spotlight keeps every volume open and lets go only when Disk Arbitration asks it to.
# Disk Arbitration waits 10 s for a program that doesn't answer, and a suspended one can't: Apple's widgets and other app
# extensions are suspended while idle, and Photos' widget listens for unmounts. They are ended first; launchd would anyway.
# Never by force: a volume with open files, or one that isn't done in 4 s, stays as it is and launchd goes on as before.
export PATH=/usr/bin:/bin:/usr/sbin:/sbin
mount | {
    while read -r dev on rest; do
        case ${rest##* (} in msdos,* | exfat,*) ;; *) continue ;; esac
        # /PlugIns/ only: the file systems' own extensions are under .../Extensions/ and must stay.
        [ "$ended" ] || { pkill -9 -f '^/System/.*/PlugIns/[^/]*\.appex/Contents/MacOS/'; ended=1; }
        (
            timeout -k 1 4 diskutil unmount "$dev" > /dev/null 2>&1
            echo "anathema: unmounted $dev before the shutdown: $?" > /dev/console
        ) &
    done
    wait
}
exit 0
