#!/usr/bin/env bash
# test/build-so.sh OUT-DIR: model.so, the model of RM and the GPU as a library: LD_PRELOAD it into a program that uses hosttest's NVK.
# Shaders do not run there, so it shows what NVK offers and what the driver accepts, not whether results are right. One job at a time.
set -euo pipefail
W=$(cd "$(dirname "$0")/../.." && pwd); O=$1; K=${K:-$W/optA/tools/m27/kext/NVClean}; T=$K/tools/clientcheck; mkdir -p "$O/inc/mach"; O=$(cd "$O" && pwd)
while read -r h; do mkdir -p "$O/inc/${h%/*}"; echo '#include "kern.h"' > "$O/inc/$h"; done < "$T/headers"
make -s -f "$K/build/nvos.mk" CLANG="clang -fPIC" NV="$W/nvw/ogkm" OUT="$O" "$O/rm.o"
F=(-fPIC -O1 -g -w -I"$O/inc" -I"$T" -DSTACK=65536 -std=gnu++17)
for f in gpusync surffence; do clang++ "${F[@]}" -c "$K/src/kext/$f.cpp" -o "$O/$f.o"; done
clang++ "${F[@]}" -DMODEL_SO -Dmain=nvktest_main -I"$W/nvk/mesa-darwin/include" -c "$W/nvk/test/nvktest.cpp" -o "$O/nvktest.o"
printf 'int smoke_main(int c, char **v) { (void)c; (void)v; return 1; }\n' > "$O/nosmoke.c"; clang -fPIC -c "$O/nosmoke.c" -o "$O/nosmoke.o"
clang -fPIC -O1 -g -w -I"$W/nvk/mesa-darwin/include" -Dmain=nvkwork_main -c "$W/nvk/work/nvkwork.c" -o "$O/nvkwork.o"
clang++ -shared -Wl,-Bsymbolic -o "$O/model.so" "$O"/{nvktest,gpusync,surffence,rm,nosmoke,nvkwork}.o -lpthread -ldl
