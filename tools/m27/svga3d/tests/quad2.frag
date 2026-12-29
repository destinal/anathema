#version 460
layout(set = 0, binding = 1) uniform texture2D pic;
layout(set = 0, binding = 2) uniform sampler smp;
layout(set = 0, binding = 3, std140) uniform U { vec4 keep; } u;
layout(location = 0) in vec2 uv;
layout(location = 0) out vec4 c;
void main() { c = texture(sampler2D(pic, smp), uv) * u.keep; }
