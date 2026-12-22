#!/bin/sh
# Builds ../pipeline/guest/anathema-metalcheck from metalcheck.c with clang and ld64.lld; no SDK, no Mac.
# build.sh --check builds it aside and compares (compiled code, so a match depends on the clang version: 23).
set -e
cd "$(dirname "$0")"
out=../pipeline/guest/anathema-metalcheck
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
"${CC:-clang}" -target x86_64-apple-macos15 -Os -Wall -Werror -c metalcheck.c -o "$tmp/metalcheck.o"
"${LD64_LLD:-ld64.lld}" -arch x86_64 -platform_version macos 15.0 15.0 -adhoc_codesign -o "$tmp/anathema-metalcheck" "$tmp/metalcheck.o" libSystem.tbd
if [ "$1" = --check ]; then
	cmp "$tmp/anathema-metalcheck" "$out" && echo "anathema-metalcheck matches metalcheck.c"
else
	install -m 755 "$tmp/anathema-metalcheck" "$out"
fi
