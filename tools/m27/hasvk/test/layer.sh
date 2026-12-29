#!/bin/bash
# layer.sh OUTDIR [CC...]: builds layer; CC = compiler with its flags (default cc -O1 -g -w)
set -e
s=$(cd "$(dirname "$0")" && pwd); o=$1; shift; mkdir -p "$o"; : > "$o/layer.h"
b() { n=$1 st=$2; shift 2; { sed -n 1,2p "$s/layer.glsl"; for x in "$@"; do echo "#define ${x/=/ }"; done; sed -n '3,$p' "$s/layer.glsl"; } > "$o/one.$st"
	glslangValidator -V --quiet --target-env vulkan1.3 --vn "$n" -o "$o/one.h" "$o/one.$st"; grep -v pragma "$o/one.h" >> "$o/layer.h"; }
b vs vert VERT; b vs_store vert VERT_STORE; b vs_small vert VERT_SMALL; b fs_none frag FRAG_NONE; b fs_small frag FRAG_SMALL
b fs_f frag FRAG T=vec4; b fs_u frag FRAG T=uvec4; b fs_i frag FRAG T=ivec4
b tx_f frag FRAG_TEX S=sampler2D; b tx_u frag FRAG_TEX S=usampler2D; b tx_i frag FRAG_TEX S=isampler2D
b ms_f frag FRAG_MS S=sampler2DMS; b ms_u frag FRAG_MS S=usampler2DMS; b ms_i frag FRAG_MS S=isampler2DMS
b cs_f comp COMP T=vec4 I=image2D; b cs_u comp COMP T=uvec4 I=uimage2D; b cs_i comp COMP T=ivec4 I=iimage2D
[ $# -gt 0 ] || set -- cc -O1 -g -w
"$@" -I"$o" -o "$o/layer" "$s/layer.c" ${LIBVK:--lvulkan}
