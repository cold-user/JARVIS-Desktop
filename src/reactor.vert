#version 330 core
layout(location=0) in vec3 position;
layout(location=1) in vec3 normal;
layout(location=2) in vec2 material;
uniform vec4 pose; // yaw, pitch, roll, rotor rotation
uniform vec4 hand;
uniform float scale;
out vec3 surface_normal;
out vec3 surface_position;
flat out int surface_material;

mat3 rx(float a) { float c=cos(a), s=sin(a); return mat3(1,0,0, 0,c,s, 0,-s,c); }
mat3 ry(float a) { float c=cos(a), s=sin(a); return mat3(c,0,-s, 0,1,0, s,0,c); }
mat3 rz(float a) { float c=cos(a), s=sin(a); return mat3(c,s,0, -s,c,0, 0,0,1); }
void main() {
    mat3 rotation = rz(pose.z) * ry(pose.x) * rx(pose.y) * rz(pose.w * material.y);
    vec3 p = rotation * position;
    p += 2.0 * cross(hand.xyz, cross(hand.xyz,p) + hand.w*p);
    vec3 n = rotation * normal;
    surface_normal = n + 2.0 * cross(hand.xyz, cross(hand.xyz,n) + hand.w*n);
    surface_position = p;
    surface_material = int(material.x);
    gl_Position = vec4(p.xy * (3.45 * scale), -p.z * 0.6, 4.5 - p.z);
}
