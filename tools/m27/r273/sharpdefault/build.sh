#!/bin/bash
# build.sh: anathema-sharp-default for macOS on Linux (clang, ld64.lld, stub lists with library names only), signed ad hoc -> pipeline/guest
set -euo pipefail; cd "$(dirname "$0")"; SDK=${SDK:-$HOME/m27/sdk/MacOSX.sdk}; T=$(mktemp -d); trap 'rm -r "$T"' EXIT; OUT=../pipeline/guest/anathema-sharp-default; L=()
stub() { printf -- "--- !tapi-tbd\ntbd-version: 4\ntargets: [ x86_64-macos ]\ninstall-name: '%s'\nexports:\n  - targets: [ x86_64-macos ]\n    symbols: [ %s ]\n...\n" "$2" "$3" > "$T/$1.tbd"; L+=("$T/$1.tbd"); }
stub libSystem /usr/lib/libSystem.B.dylib dyld_stub_binder
stub objc /usr/lib/libobjc.A.dylib _objc_msgSend
stub AppKit /System/Library/Frameworks/AppKit.framework/Versions/C/AppKit _stub_AppKit
for f in CoreFoundation CoreGraphics ColorSync; do stub $f "/System/Library/Frameworks/$f.framework/Versions/A/$f" "_stub_$f"; done
nice -n 39 clang -target x86_64-apple-macos14 -isysroot "$SDK" -O2 -Wall -Wextra -Wno-deprecated-declarations -ffile-prefix-map="$PWD=." -c anathema-sharp-default.c -o "$T/a.o"
nice -n 39 ld64.lld -arch x86_64 -platform_version macos 14.0 14.0 -undefined dynamic_lookup -adhoc_codesign -o $OUT "$T/a.o" "${L[@]}"
! strings -a $OUT | grep -E '/home/|/Users/'; ls -l $OUT
