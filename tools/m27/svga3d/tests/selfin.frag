#version 460
layout(input_attachment_index = 0, set = 0, binding = 1) uniform subpassInput t;
layout(location = 0) out vec4 c0;
void main() { c0 = subpassLoad(t) + 10. / 255.; }
