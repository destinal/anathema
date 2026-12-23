#!/bin/bash
# smallload.sh OUTDIR [CC...]: builds smallload; CC = compiler with its flags (default cc -O1 ... -lvulkan). The shaders are written here: one switch case for each type and constant offset
set -e
s=$(cd "$(dirname "$0")" && pwd); o=$1; shift; mkdir -p "$o"; : > "$o/smallload.inc"
T=(float16_t f16vec2 f16vec3 f16vec4 float vec2 vec3 vec4 int16_t i16vec2 i16vec3 i16vec4); A=(2 2 2 2 4 4 4 4 2 2 2 2); W=(",0,0,0" ",0,0" ",0" "" ",0,0,0" ",0,0" ",0" "" ",0,0,0" ",0,0" ",0" ""); C=(float vec2 vec3 vec4 float vec2 vec3 vec4 int ivec2 ivec3 ivec4)
{	echo 'layout(push_constant) uniform P { uvec2 a; } pc;'
	for k in ${!T[@]}; do echo "layout(buffer_reference, scalar, buffer_reference_align = ${A[k]}) readonly buffer R$k { ${T[k]} v; };"; done
	echo 'uvec2 at(int o) { uint lo = pc.a.x + uint(o); return uvec2(lo, pc.a.y); }'   # the program makes sure that nothing carries
	echo 'vec4 load(int i) { int k = i / 32, o = (i & 15) * (k >= 4 && k < 8 ? 4 : 2); if ((i & 16) != 0) switch (k) {'
	for k in ${!T[@]}; do echo "case $k: return vec4(${C[k]}(R$k(at(o)).v)${W[k]});"; done
	echo '} else switch (k) {'   # nested: lavapipe takes no more than about 80 cases
	for k in ${!T[@]}; do echo "case $k: switch (i & 15) {"; for n in {0..15}; do echo "case $n: return vec4(${C[k]}(R$k(at($((n*A[k])))).v)${W[k]});"; done; echo '} break;'; done
	echo '} return vec4(-1); }'; } > "$o/load.glsl"
H='#version 460
#extension GL_EXT_buffer_reference_uvec2 : require
#extension GL_EXT_scalar_block_layout : require
#extension GL_EXT_shader_16bit_storage : require'
P='gl_PointSize = 1; gl_Position = vec4((gl_VertexIndex % 32 + .5) / 16. - 1, (gl_VertexIndex / 32 + .5) / 8. - 1, 0, 1);'
{ echo "$H"; cat "$o/load.glsl"; echo "layout(location = 0) flat out vec4 v; void main() { $P v = load(gl_VertexIndex); }"; } > "$o/v0.vert"
{ echo "$H"; echo "layout(location = 0) flat in vec4 v; layout(location = 0) out vec4 c; void main() { c = v; }"; } > "$o/f0.frag"
{ echo "$H"; echo "layout(location = 0) flat out int i; void main() { $P i = gl_VertexIndex; }"; } > "$o/v1.vert"
{ echo "$H"; cat "$o/load.glsl"; echo "layout(location = 0) flat in int i; layout(location = 0) out vec4 c; void main() { c = load(i); }"; } > "$o/f1.frag"
for f in v0.vert f0.frag v1.vert f1.frag; do glslangValidator -V --quiet --target-env vulkan1.3 -x -o "$o/one.inc" "$o/$f"; { echo "static const uint32_t ${f:0:1}s${f:1:1}[] = {"; cat "$o/one.inc"; echo "};"; } >> "$o/smallload.inc"; done
[ $# -gt 0 ] || set -- cc -O1 -g -w
"$@" -I"$o" -o "$o/smallload" "$s/smallload.c" ${LIBVK:--lvulkan} -lm
