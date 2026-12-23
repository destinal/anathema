#!/usr/bin/env bash
# build.sh OUT.so: the stand-in library that hasvk is linked with (Linux, libdrm headers)
set -e; cd "$(dirname "$0")"
gcc -O2 -g -Wall -Wextra -Wno-format -shared -fPIC -Iinclude $(pkg-config --cflags libdrm) -o "$1" standin.c $(pkg-config --libs libdrm) -lpthread
