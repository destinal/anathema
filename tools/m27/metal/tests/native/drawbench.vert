#version 460
// SPDX-License-Identifier: MIT
#extension GL_EXT_buffer_reference : require
layout(location=0) in vec2 p; layout(location=1) in vec2 uv; layout(location=2) in vec4 c;
layout(buffer_reference, std430) buffer A { vec4 m; };
layout(push_constant) uniform P { A vs; A fs; } pc;
layout(location=0) out vec2 ouv; layout(location=1) out vec4 oc;
void main() { gl_Position = vec4(p * pc.vs.m.x, 0, 1); ouv = uv; oc = c; }
