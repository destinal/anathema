#!/bin/bash
# vertimage.sh OUTDIR [CC...]: builds vertimage; CC = compiler with its flags (default cc -O1 ... -lvulkan)
set -e
s=$(cd "$(dirname "$0")" && pwd); o=$1; shift; mkdir -p "$o"; : > "$o/vertimage.inc"
g() { glslangValidator -V --quiet -x -o "$o/one.inc" "${@:2}"; { echo "static const uint32_t $1[] = {"; cat "$o/one.inc"; echo "};"; } >> "$o/vertimage.inc"; }
v() { g "vs_$1" "-DFMT=$2" "-DIMG=$3" "-DCOORD=$4" "-DSIZE=$5" "$s/vertimage.vert"; }
g fs "$s/vertimage.frag"
v 0 r32ui uimage2D c.xy "imageSize(im),0,0"
v 1 rgba8 image2D c.xy "imageSize(im),0,0"
v 2 rgba16f image2DArray c "imageSize(im),0"
v 3 rgba32f image3D c "imageSize(im),0"
v 4 r16f image2D c.xy "imageSize(im),0,0"
v 5 rgba8i iimage2D c.xy "imageSize(im),0,0"
v 6 rgba16ui uimageCube c "imageSize(im),0,0"
v 7 r32f imageBuffer n "imageSize(im),0,0,0"
v 8 r32i iimage1D c.x "imageSize(im),0,0,0"
g vs_9 --target-env vulkan1.2 "$s/vertubo.vert"
[ $# -gt 0 ] || set -- cc -O1 -g -w
"$@" -I"$o" -o "$o/vertimage" "$s/vertimage.c" ${LIBVK:--lvulkan}
