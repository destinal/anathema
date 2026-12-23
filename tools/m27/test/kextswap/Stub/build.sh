#!/bin/bash
# the place holder for the driver BID, linked to OUT (hot.py runs it through tools/m27/kext/portable/build.sh)
set -e
cd "$(dirname "$0")"
SDK=$(xcrun --sdk macosx --show-sdk-path); H=$SDK/System/Library/Frameworks/Kernel.framework/Headers
F="-arch x86_64 -mkernel -fno-builtin -nostdinc -I$H -DKERNEL -DKERNEL_PRIVATE -DAPPLE -DNeXT -mmacosx-version-min=12.0 -O2 -Wall"
clang $F "-DNAME=$BID" -c stub.c -o "$OUT.s.o"
clang $F -c kmod_glue.c -o "$OUT.k.o"
clang++ -arch x86_64 -mmacosx-version-min=12.0 -nostdlib -Xlinker -kext -Xlinker -export_dynamic "$OUT.s.o" "$OUT.k.o" -o "$OUT"
