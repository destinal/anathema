#!/usr/bin/env bash
# test/build.sh OUT-DIR: nvktest, from clientcheck's parts (tools/clientcheck/run.sh)
set -euo pipefail
W=$(cd "$(dirname "$0")/../.." && pwd); O=$1; K=${K:-$W/optA/tools/m27/kext/NVClean}; T=$K/tools/clientcheck; mkdir -p "$O/inc/mach"; O=$(cd "$O" && pwd)
while read -r h; do mkdir -p "$O/inc/${h%/*}"; echo '#include "kern.h"' > "$O/inc/$h"; done < "$T/headers"
make -s -f "$K/build/nvos.mk" NV="$W/nvw/ogkm" OUT="$O" "$O/rm.o"
F=(-O1 -g -w -I"$O/inc" -I"$T" -DSTACK=65536 -std=gnu++17)
for f in gpusync surffence; do clang++ "${F[@]}" -c "$K/src/kext/$f.cpp" -o "$O/$f.o" & done
clang++ "${F[@]}" -I"$W/nvk/mesa-darwin/include" -c "$W/nvk/test/nvktest.cpp" -o "$O/nvktest.o"; wait
printf 'int smoke_main(int c, char **v) { (void)c; (void)v; return 1; }\n' > "$O/nosmoke.c"; clang -c "$O/nosmoke.c" -o "$O/nosmoke.o"
clang -O1 -g -w -I"$W/nvk/mesa-darwin/include" -Dmain=nvkwork_main -c "$W/nvk/work/nvkwork.c" -o "$O/nvkwork.o"
clang++ -rdynamic -o "$O/nvktest" "$O"/{nvktest,gpusync,surffence,rm,nosmoke,nvkwork}.o -lpthread -ldl
