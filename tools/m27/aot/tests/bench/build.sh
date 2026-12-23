#!/bin/bash
# build.sh OUT NAME=TOOL...   (on a Mac) the speed tests natively for x86_64 and arm64 -> OUT/{native,arm64}, and the arm64 ones translated by each
# TOOL (a folder with m27aot and rt/, as ../../fulltrans/build.sh makes it) -> OUT/NAME
set -euo pipefail
[ $# -ge 1 ] || { sed -n 2,3p "$0"; exit 64; }
here=$(cd "$(dirname "$0")" && pwd) out=$1; shift
mkdir -p "$out"; out=$(cd "$out" && pwd)
for a in x86_64:native arm64:arm64; do
    t="-target ${a%%:*}-apple-macos14" d=$out/${a#*:}; mkdir -p "$d"
    clang $t -O2 -w "$here/kernels.c" -o "$d/kernels"
    clang $t -O2 -w -dynamiclib "$here/calls_lib.c" -framework CoreGraphics -install_name @executable_path/libcalls.dylib -o "$d/libcalls.dylib"
    clang $t -O2 -w -fno-objc-arc "$here/calls.m" "$d/libcalls.dylib" -framework Foundation -framework CoreGraphics -o "$d/calls"
    swiftc $t -O -suppress-warnings "$here/swiftcalls.swift" -o "$d/swiftcalls"
done
for v in "$@"; do
    n=${v%%=*} tool=${v#*=}; rm -rf "$out/$n"; mkdir -p "$out/$n"
    for p in kernels calls libcalls.dylib swiftcalls; do
        # as the installer runs it: no FMA, since the result may go to a computer without it
        env M27AOT_X86_FMA=0 "$tool/m27aot" "$out/arm64/$p" -o "$out/$n/$p" --work "$out/work" --jobs 4 --portable --rt-objs "$tool/rt" --name "$p" \
            --backend cranelift > "$out/$n/$p.log" 2>&1 || { tail -3 "$out/$n/$p.log"; exit 1; }
        rm -rf "$out/work"
    done
done
