#version 460
#extension GL_EXT_buffer_reference : require
layout(buffer_reference, std430) readonly buffer T { float x[]; };
layout(push_constant) uniform P { T t; float a; uint at; } p;
/* covers everything only if the .5 that the pass before stored can be read */
void main() { float one = 2 * p.t.x[p.at]; gl_Position = vec4(gl_VertexIndex == 1 ? 3 * one : -one, gl_VertexIndex == 2 ? 3 * one : -one, 0, 1); }
