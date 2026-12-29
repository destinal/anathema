#!/usr/bin/env bash
# build.sh OUT.so [gen8]: the stand-in library that hasvk is linked with (Linux, libdrm headers). gen8: a HD 6000 that isn't there, see nochip.h
# KEXT: the folder with NVClean and AnathemaHSW (for gen8 one that has the Gen8 checker)
set -e; KEXT=$(cd "${KEXT:-$(dirname "$0")/../../kext}" && pwd); out=$(realpath -m "$1"); cd "$(dirname "$0")"
D=(-O2 -g -Wall -Wextra -Wno-format -fPIC -I"$KEXT" $(pkg-config --cflags libdrm))
if [ "${2:-}" = gen8 ]; then
	g++ -std=gnu++17 "${D[@]}" -c -o "$out.check.o" check8.cpp
	gcc "${D[@]}" -DGEN8 -Iinclude -c -o "$out.o" standin.c
	g++ -shared -o "$out" "$out.o" "$out.check.o" $(pkg-config --libs libdrm) -lpthread; rm "$out.o" "$out.check.o"
else gcc -shared "${D[@]}" -Iinclude -o "$out" standin.c $(pkg-config --libs libdrm) -lpthread; fi
