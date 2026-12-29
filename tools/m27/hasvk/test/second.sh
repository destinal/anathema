#!/bin/bash
# second.sh OUTDIR [CC...]: builds second; CC = compiler with its flags (default cc -O1 ... -lvulkan)
set -e
s=$(cd "$(dirname "$0")" && pwd); o=$1; shift; mkdir -p "$o"
glslangValidator -V --quiet --target-env vulkan1.1 --vn code -o "$o/second.inc" "$s/second.comp"
[ $# -gt 0 ] || set -- cc -O1 -g -w
"$@" -I"$o" -o "$o/second" "$s/second.c" ${LIBVK:--lvulkan}
