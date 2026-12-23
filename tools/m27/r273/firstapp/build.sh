#!/bin/sh
# Builds ../pipeline/guest/anathema-first-app from first-app.c with clang and ld64.lld; no SDK, no Mac. Runs test.c first.
# build.sh --check builds it aside and compares (compiled code, so a match depends on the clang version: 23).
set -e
cd "$(dirname "$0")"
out=../pipeline/guest/anathema-first-app
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
"${CC:-clang}" -Wall -Werror -Wno-initializer-overrides -o "$tmp/test" test.c
"$tmp/test"
"${CC:-clang}" -target x86_64-apple-macos15 -fno-stack-protector -Os -Wall -Werror -c first-app.c -o "$tmp/first-app.o"
"${LD64_LLD:-ld64.lld}" -arch x86_64 -platform_version macos 15.0 15.0 -adhoc_codesign -o "$tmp/anathema-first-app" "$tmp/first-app.o" \
	libobjc.tbd CoreFoundation.tbd CoreGraphics.tbd Foundation.tbd -needed_library AppKit.tbd libSystem.tbd
if [ "$1" = --check ]; then
	cmp "$tmp/anathema-first-app" "$out" && echo "anathema-first-app matches first-app.c"
else
	install -m 755 "$tmp/anathema-first-app" "$out"
fi
