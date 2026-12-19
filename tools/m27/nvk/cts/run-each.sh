#!/usr/bin/env bash
# run-each.sh OUT-DIR LIST LIBRARY [JOBS]: every case of LIST in a process of its own; OUT-DIR/result.txt as run-linux.sh. PRE: a library to preload
set -uo pipefail
W=$(cd "$(dirname "$0")" && pwd); mkdir -p "$1"; O=$(cd "$1" && pwd); l=$(realpath "$2"); export W O LIB=$3 X=${DEQP:-$W/t-nvk/deqp-vk} D=$W/build-linux/external/vulkancts/modules/vulkan; j=${4:-8}; cd "$O"
one() { local n=$1 c=$2; timeout ${T:-60} env ${PRE:+LD_PRELOAD=$PRE} "$X" --deqp-vk-library-path="$LIB" --deqp-archive-dir="$D" --deqp-log-images=disable --deqp-shadercache=disable --deqp-log-filename="$n.qpa" --deqp-case="$c" > "$n.out" 2> "$n.err"; echo "$n $c exit $?"; }; export -f one
cut -f1 "$l" | awk '{printf "%04d %s\n",NR,$1}' | xargs -P "$j" -L 1 bash -c 'one "$0" "$1"' > exits 2> sh.err
cut -f1 "$l" > names; python3 "$W/results.py" names ????.qpa > result.txt; cut -f2 result.txt | sort | uniq -c; grep -vE 'exit [01]$' exits
