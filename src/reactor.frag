#version 330 core
in vec3 surface_normal;
in vec3 surface_position;
flat in int surface_material;
uniform float energy;
out vec4 color;

void main() {
    vec3 n=normalize(surface_normal);
    vec3 v=normalize(vec3(0,0,4.5)-surface_position);
    vec3 reflection=reflect(-v,n);
    vec3 key=normalize(vec3(-0.65,0.68,0.72));
    vec3 rim=normalize(vec3(0.9,0.32,0.35));
    float diffuse = max(dot(n,key),0.0)*0.40 + max(dot(n,rim),0.0)*0.12;
    float fresnel=pow(1.0-max(dot(n,v),0.0),4.0);
    float softbox=pow(max(dot(reflection,key),0.0),18.0);
    float strip=pow(max(dot(reflection,rim),0.0),48.0);
    float lower=pow(max(dot(reflection,normalize(vec3(0,-0.8,0.4))),0.0),16.0);
    vec3 base=vec3(0.027);
    float metallic=0.8;
    float alpha=1.0;
    if(surface_material==0) base=vec3(0.18);
    if(surface_material==2) {base=vec3(0.009);metallic=0.25;}
    if(surface_material==3) {base=vec3(0.04,0.05,0.06);metallic=0.8;alpha=0.19+0.58*fresnel;}
    if(surface_material==4) {base=vec3(0.46,0.50,0.51);metallic=0.18;}
    if(surface_material==5) base=vec3(0.28,0.18,0.11);
    vec3 light=base*(0.12+diffuse) + vec3(softbox*0.76+strip*0.95+lower*0.08+fresnel*0.21)*metallic;
    if(surface_material==3 || surface_material==4)
        light += vec3(0.025,0.22,0.35)*energy*(0.6+fresnel);
    vec3 tone=pow(clamp(light,0.0,1.0),vec3(0.48));
    color=vec4(tone*alpha,alpha);
}
