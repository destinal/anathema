#!/bin/bash
# builds AnathemaSwapTest.kext; BUILD=name is what it logs (on Linux: through tools/m27/kext/portable/build.sh)
set -e
cd "$(dirname "$0")"
SDK=$(xcrun --sdk macosx --show-sdk-path); H=$SDK/System/Library/Frameworks/Kernel.framework/Headers
F="-arch x86_64 -mkernel -fno-builtin -nostdinc -I$H -DKERNEL -DKERNEL_PRIVATE -DAPPLE -DNeXT -mmacosx-version-min=12.0 -O2 -Wall"
clang $F -DBUILD="\"${BUILD:-one}\"" -c swaptest.c -o s.o
clang $F -c kmod_glue.c -o k.o
clang++ -arch x86_64 -mmacosx-version-min=12.0 -nostdlib -Xlinker -kext -Xlinker -export_dynamic s.o k.o -o AnathemaSwapTest
rm -rf AnathemaSwapTest.kext && mkdir -p AnathemaSwapTest.kext/Contents/MacOS
cp Info.plist AnathemaSwapTest.kext/Contents/ && cp AnathemaSwapTest AnathemaSwapTest.kext/Contents/MacOS/
