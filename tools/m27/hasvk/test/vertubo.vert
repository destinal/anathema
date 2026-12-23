#version 450
#extension GL_EXT_scalar_block_layout : require
// vertimage.c: uniform vectors that go on in the next 16 bytes (patch 0006); vertex N draws vector N, each read at an offset known to the compiler
layout(scalar, binding = 0) uniform U { float a, b; vec3 v[8]; } u;
layout(location = 0) flat out vec4 o;
void main()
{
    int n = gl_VertexIndex; vec3 r = vec3(8, 8, 0);
    if (n == 0) r = u.v[0]; else if (n == 1) r = u.v[1]; else if (n == 2) r = u.v[2]; else if (n == 3) r = u.v[3];
    else if (n == 4) r = u.v[4]; else if (n == 5) r = u.v[5]; else if (n == 6) r = u.v[6]; else if (n == 7) r = u.v[7];
    o = vec4(r, n == 255 ? 0 : 1); gl_PointSize = 1; gl_Position = vec4((vec2(n % 16, n / 16) + .5) / 8 - 1, 0, 1);
}
