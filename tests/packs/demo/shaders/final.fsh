#version 120
#include "lib/settings.glsl"
uniform sampler2D colortex0;
varying vec2 texcoord;
void main() {
    vec3 color = texture2D(colortex0, texcoord).rgb;
    float grey = dot(color, vec3(0.299, 0.587, 0.114));
    color = mix(vec3(grey), color, SATURATION);
    color /= max(1.0, max3(color));
#ifdef VIGNETTE
    color *= 1.0 - 0.6 * dot(texcoord - 0.5, texcoord - 0.5);
#endif
    gl_FragColor = vec4(color, 1.0);
}
