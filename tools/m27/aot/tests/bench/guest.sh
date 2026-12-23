#!/bin/bash
# guest.sh DIR ROUNDS NAME...   (in macOS on x86_64) runs every version's tests in turn, ROUNDS times, so that whatever slows the computer for a while
# hits all of them: lines "version round case ns checksum". The order turns by one each round.
cd "$1" || exit 1; r=$2; shift 2; n=$#
for i in $(seq "$r"); do
    for p in kernels calls swiftcalls; do
        for v in "$@"; do "./$v/$p" $ONLY 2>/dev/null | sed "s/^/$v $i /" || echo "$v $i $p FAILED"; [ "${PIPESTATUS[0]}" = 0 ] || echo "$v $i $p.FAILED 0 0"; done
    done
    f=$1; shift; set -- "$@" "$f"
done
