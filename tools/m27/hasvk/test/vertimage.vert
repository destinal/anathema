#version 450
// vertimage.c: vertex number N reads texel N of a storage image and draws it as pixel N; the last one draws the size
layout(binding = 0, FMT) readonly uniform IMG im;
layout(location = 0) flat out vec4 o;
void main()
{
    int n = gl_VertexIndex; ivec3 c = ivec3(n % 8, n / 8 % 8, n / 64);
    o = n == 255 ? vec4(SIZE) : vec4(imageLoad(im, COORD));
    gl_PointSize = 1; gl_Position = vec4((vec2(n % 16, n / 16) + .5) / 8 - 1, 0, 1);
}
