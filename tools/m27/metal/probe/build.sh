#!/bin/bash
# Builds the Metal stub device probe on Linux (or macOS) with LLVM clang and ld64.lld against the macOS SDK that
# tools/m27 fetches (SDK=path, default ~/m27/sdk/MacOSX.sdk; needs the full SDK, not only Kernel.framework):
#   out/AnathemaMetalProbe.bundle   the plugin (x86_64 MH_BUNDLE, ad-hoc signed)
#   out/mtlprobe, out/libprobeio.dylib   the test program and its IOKit call logger (@executable_path)
# The kernel side is AnathemaAccel's AnathemaMetalProbe service (boot-arg anaprobe=N).
set -euo pipefail
cd "$(dirname "$0")"
SDK=${SDK:-$HOME/m27/sdk/MacOSX.sdk}
[ -f "$SDK/System/Library/Frameworks/Metal.framework/Metal.tbd" ] || { echo "no full SDK at $SDK (SDK=...)" >&2; exit 1; }
O=${OUT:-out}
rm -rf "$O" && mkdir -p "$O/AnathemaMetalProbe.bundle/Contents/MacOS"
CF="-target x86_64-apple-macos27.0 -isysroot $SDK -O1 -g0 -Wall -Wno-protocol -Wno-objc-protocol-property-synthesis -Wno-unused-function -fno-objc-arc"
LD="ld64.lld -arch x86_64 -platform_version macos 27.0 27.2 -syslibroot $SDK -adhoc_codesign -dead_strip"
PF=$SDK/System/Library/PrivateFrameworks
clang $CF -c device.m -o "$O/device.o"
$LD -bundle -o "$O/AnathemaMetalProbe.bundle/Contents/MacOS/AnathemaMetalProbe" "$O/device.o" \
	-framework Foundation -framework CoreFoundation -framework IOKit -framework Metal -F "$PF" -framework IOGPU -lobjc -lSystem
cp Info.plist "$O/AnathemaMetalProbe.bundle/Contents/"
clang $CF -c probeio.c -o "$O/probeio.o"
$LD -dylib -install_name @executable_path/libprobeio.dylib -o "$O/libprobeio.dylib" "$O/probeio.o" \
	-framework CoreFoundation -framework IOKit -lobjc -lSystem
clang $CF -c mtlprobe.m -o "$O/mtlprobe.o"
$LD -execute -o "$O/mtlprobe" "$O/mtlprobe.o" "$O/libprobeio.dylib" -framework Foundation -framework Metal \
	-framework IOKit -lobjc -lSystem
rm -f "$O"/*.o
echo "built: $(cd "$O" && ls -d AnathemaMetalProbe.bundle mtlprobe libprobeio.dylib | tr '\n' ' ')"
