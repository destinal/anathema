#version 460
layout(push_constant) uniform P { vec4 rect; } p;   /* x0 y0 x1 y1 on the screen */
layout(location = 0) out vec2 uv;
void main() {
   int i = gl_VertexIndex - 40 - gl_InstanceIndex;   /* wrong if the first vertex or instance is lost */
   uv = vec2(i & 1, i >> 1);
   gl_Position = vec4(mix(p.rect.xy, p.rect.zw, uv), 0, 1);
}
