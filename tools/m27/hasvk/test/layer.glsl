// layer.glsl: every shader of layer.c, one per define (layer.sh)
#version 460
#extension GL_EXT_buffer_reference : require
#extension GL_EXT_shader_explicit_arithmetic_types : require
#extension GL_EXT_shader_image_load_formatted : require
layout(push_constant) uniform P { uint64_t at; float v; uint n; } p;
layout(buffer_reference, std430) buffer U { uint n; uint v[]; };
#ifdef VERT
void main() { gl_Position = vec4(gl_VertexIndex == 1 ? 3 : -1, gl_VertexIndex == 2 ? 3 : -1, p.v, 1); }
#endif
#ifdef VERT_STORE       // a vertex function that writes: into a buffer through its address, with an atomic, and into a texture
layout(set = 0, binding = 1) uniform writeonly image2D to;
void main() {
	U u = U(p.at); uint i = atomicAdd(u.n, 1); u.v[gl_VertexIndex] = i + 7; imageStore(to, ivec2(gl_VertexIndex, 0), vec4(0.5));
	gl_Position = vec4(gl_VertexIndex == 1 ? 3 : -1, gl_VertexIndex == 2 ? 3 : -1, p.v, 1);
}
#endif
#ifdef VERT_SMALL       // half, double and 8/16 bit in a vertex function
void main() {
	U u = U(p.at); float16_t h = float16_t(p.v) * float16_t(gl_VertexIndex + 1); double d = double(p.v) * gl_VertexIndex + 0.25lf; int16_t s = int16_t(gl_VertexIndex) * 3s; int8_t b = int8_t(s);
	gl_Position = vec4(gl_VertexIndex == 1 ? 3 : -1, gl_VertexIndex == 2 ? 3 : -1, float(h) * 0.1 + float(d) * 0.1 + float(s + int(b)) * 0.01, 1);
}
#endif
#ifdef FRAG
layout(location = 0) out T to;
void main() { to = T(p.v); }
#endif
#ifdef FRAG_NONE
void main() {}
#endif
#ifdef FRAG_SMALL
layout(location = 0) out vec4 to;
void main() { f16vec4 h = f16vec4(gl_FragCoord) * 0.5hf; double d = double(gl_FragCoord.x) / 3.0lf; to = vec4(h) + vec4(sqrt(d)); }
#endif
#ifdef FRAG_TEX
layout(set = 0, binding = 0) uniform S from; layout(location = 0) out vec4 to;
void main() { to = vec4(texture(from, gl_FragCoord.xy / 8 - 0.5)); }    // half of it is border
#endif
#ifdef FRAG_MS
layout(set = 0, binding = 0) uniform S from; layout(location = 0) out vec4 to;
void main() { to = vec4(texelFetch(from, ivec2(gl_FragCoord.xy), gl_SampleID & 1)); }
#endif
#ifdef COMP
layout(local_size_x = 8, local_size_y = 8) in; layout(set = 0, binding = 1) uniform writeonly I to;
void main() { imageStore(to, ivec2(gl_GlobalInvocationID.xy), T(p.v)); }
#endif
