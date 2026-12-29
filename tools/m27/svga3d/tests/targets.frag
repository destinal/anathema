#version 460
#extension GL_EXT_buffer_reference : require
layout(buffer_reference, std430) buffer T { float x[]; };
layout(push_constant) uniform P { T t; float a; uint at; } p;
layout(location = 0) out vec4 c0;
layout(location = 1) out vec4 c1;
void main() { p.t.x[p.at + uint(gl_FragCoord.x)] = p.a + gl_FragCoord.x; c0 = vec4(p.a, 0, 0, 1); c1 = vec4(0, p.a, 0, 1); }
