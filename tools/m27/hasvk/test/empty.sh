#!/bin/bash
# empty.sh OUTDIR [CC...]: builds empty; CC = compiler with its flags (default cc -O1 ... -lvulkan)
set -e
s=$(cd "$(dirname "$0")" && pwd); o=$1; shift; mkdir -p "$o"
glslangValidator -V --quiet --target-env vulkan1.1 --vn code -o "$o/empty.inc" "$s/empty.comp"
[ $# -gt 0 ] || set -- cc -O1 -g -w
"$@" -I"$o" -o "$o/empty" "$s/empty.c" ${LIBVK:--lvulkan}
