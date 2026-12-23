#!/bin/bash
# builds AnathemaHSW.kext (x86_64) against the SDK's Kernel.framework headers
set -e
cd "$(dirname "$0")"
SDK=$(xcrun --sdk macosx --show-sdk-path); H=$SDK/System/Library/Frameworks/Kernel.framework/Headers
F="-arch x86_64 -mkernel -fno-builtin -nostdinc -I$H -DKERNEL -DKERNEL_PRIVATE -DAPPLE -DNeXT -mmacosx-version-min=12.0 -O2 -Wall -Wno-deprecated-declarations -Wno-sign-conversion -Wno-implicit-int-conversion -Wno-inconsistent-missing-override -Wframe-larger-than=2048"
CXX="-fapple-kext -std=gnu++17 -fno-rtti -fno-exceptions -Wno-unused-parameter"
for f in AnathemaHSW hgt hgt_eu; do clang++ $F $CXX -c $f.cpp -o $f.o; done
clang $F -c info.c -o i.o
clang $F -c kmod_glue.c -o k.o
clang++ -arch x86_64 -mmacosx-version-min=12.0 -nostdlib -Xlinker -kext -Xlinker -export_dynamic AnathemaHSW.o hgt.o hgt_eu.o i.o k.o -o AnathemaHSW
rm -rf AnathemaHSW.kext && mkdir -p AnathemaHSW.kext/Contents/MacOS
cp Info.plist AnathemaHSW.kext/Contents/ && cp AnathemaHSW AnathemaHSW.kext/Contents/MacOS/
rm -f ./*.o AnathemaHSW
