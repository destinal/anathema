#!/usr/bin/env bash
# build.sh: nvkwork for macOS (nvkwork-mac) and Linux (nvkwork-linux). SDK= the macOS SDK
set -euo pipefail
cd "$(dirname "$0")"; F=(-O1 -Wall -Wextra -Wno-missing-field-initializers -I"${MESA:-../mesa-darwin}/include")
clang "${F[@]}" -rdynamic -o nvkwork-linux nvkwork.c -ldl & a=$!
clang -target x86_64-apple-macos13 -isysroot "${SDK:-$HOME/m27/sdk/MacOSX.sdk}" -fuse-ld=lld -Wl,-adhoc_codesign "${F[@]}" -o nvkwork-mac nvkwork.c
wait $a
