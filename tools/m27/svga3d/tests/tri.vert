#version 450
layout(location=0) in vec2 p; layout(location=1) in vec3 c; layout(location=0) out vec3 o;
void main(){ gl_Position=vec4(p,0,1); o=c; }
