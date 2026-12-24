#!/bin/bash
# pipe.sh OUTDIR [CC...]: builds pipe; CC = compiler with its flags (default cc -O1 ... -lvulkan)
set -e
s=$(cd "$(dirname "$0")" && pwd); o=$1; shift; mkdir -p "$o"
printf '#version 450\nvoid main() { gl_Position = vec4(0); }\n' > "$o/plain.vert"; glslangValidator -V --quiet -x -o "$o/one.inc" "$o/plain.vert"
{ echo "static const uint32_t plainvs[] = {"; cat "$o/one.inc"; echo "};"; } > "$o/pipe.inc"
[ $# -gt 0 ] || set -- cc -O1 -g -w
"$@" -I"$o" -o "$o/pipe" "$s/pipe.c" ${LIBVK:--lvulkan}
