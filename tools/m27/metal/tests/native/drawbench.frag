#version 460
// SPDX-License-Identifier: MIT
#extension GL_EXT_buffer_reference : require
layout(buffer_reference, std430) buffer A { vec4 m; };
layout(push_constant) uniform P { A vs; A fs; } pc;
layout(location=0) in vec2 uv; layout(location=1) in vec4 c; layout(location=0) out vec4 o;
void main() { o = c * pc.fs.m + uv.xyxy * 0.001; }
