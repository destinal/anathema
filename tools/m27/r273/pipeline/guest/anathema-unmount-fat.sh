#!/bin/sh
# Installed as /usr/libexec/mantashutdownhelper: the program launchd runs, and waits for, before it stops anything.
# FAT and exFAT volumes are served by programs (FSKit). The one behind a mounted volume doesn't leave when launchd stops
# it: 5 s of waiting, then SIGKILL, and the volume stays marked as not cleanly removed. So the volumes go first.
# umount before diskutil: Disk Arbitration first asks every program that listens and waits up to 10 s for each. After a
# log-out (Apple menu) the machine is so busy that some answer too late. umount asks nobody, but Spotlight's indexer keeps
# every volume open: its programs that have this volume open are ended, launchd would do it a moment later. The index of
# the other volumes stays alone, except that mds itself starts again.
# diskutil has the rest of the time, for whoever else lets go only when asked. Apple's widgets and other app extensions
# are suspended while idle and can't answer, and Photos' widget listens for unmounts. They are ended first.
# Never by force: a volume with open files, or one that isn't done in 4 s, stays as it is and launchd goes on as before.
export PATH=/usr/bin:/bin:/usr/sbin:/sbin
mount | {
    while read -r dev on rest; do
        case ${rest##* (} in msdos,* | exfat,*) ;; *) continue ;; esac
        # /PlugIns/ only: the file systems' own extensions are under .../Extensions/ and must stay.
        [ "$ended" ] || { pkill -9 -f '^/System/.*/PlugIns/[^/]*\.appex/Contents/MacOS/'; ended=1; }
        (
            timeout -k 1 4 sh -c '
                for sig in TERM KILL KILL KILL; do
                    umount "$1" && exit
                    mount | grep -q "^$1 on " || exit 0 # Disk Arbitration was faster: it does the same at a log-out
                    pids=$(lsof -t -a -c mds -c mdworker -- "$2")
                    [ "$pids" ] && kill -$sig $pids
                    sleep 0.2
                done
                exec diskutil unmount "$1"' - "$dev" "${rest% (*}" > /dev/null 2>&1
            echo "anathema: unmounted $dev before the shutdown: $?" > /dev/console
        ) &
    done
    wait
}
exit 0
