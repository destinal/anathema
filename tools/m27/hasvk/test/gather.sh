#!/bin/bash
# gather.sh OUTDIR [CC...]: builds gather; CC = compiler with its flags (default cc -O1 ... -lvulkan)
set -e
s=$(cd "$(dirname "$0")" && pwd); o=$1; shift; mkdir -p "$o"; : > "$o/gather.inc"
g() { glslangValidator -V --quiet -x -o "$o/one.inc" "${@:2}"; { echo "static const uint32_t $1[] = {"; cat "$o/one.inc"; echo "};"; } >> "$o/gather.inc"; }
g cs_f -DSAMPLER=sampler2D -DVEC=vec4 "$s/gather.comp"
g cs_u -DSAMPLER=usampler2D -DVEC=uvec4 "$s/gather.comp"
g cs_i -DSAMPLER=isampler2D -DVEC=ivec4 "$s/gather.comp"
[ $# -gt 0 ] || set -- cc -O1 -g -w
"$@" -I"$o" -o "$o/gather" "$s/gather.c" ${LIBVK:--lvulkan}
