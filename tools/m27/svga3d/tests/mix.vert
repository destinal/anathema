#version 460
#extension GL_EXT_buffer_reference : require
layout(buffer_reference, std430, buffer_reference_align = 4) readonly buffer Table { float green[]; };
layout(push_constant) uniform P { Table t; float x, y; } p;
layout(location = 0) in vec2 pos;
layout(location = 1) in float red;
layout(location = 0) out vec2 rg;
void main() { rg = vec2(red, p.t.green[gl_VertexIndex]); gl_Position = vec4(pos + vec2(p.x, 0), 0, 1); }
