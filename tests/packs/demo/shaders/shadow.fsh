#version 120
uniform sampler2D tex;
varying vec2 texcoord;
void main() {
    if (texture2D(tex, texcoord).a < 0.1) discard;
    gl_FragData[0] = vec4(1.0);
}
