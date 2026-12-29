#version 460
layout(set = 0, binding = 0) uniform sampler2D pic;
layout(location = 0) in vec2 rg;
layout(location = 0) out vec4 c;
void main() { c = vec4(rg, texture(pic, vec2(.5)).b, 1); }
