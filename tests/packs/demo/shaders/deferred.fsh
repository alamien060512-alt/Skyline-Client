#version 120
#include "/lib/settings.glsl"
uniform sampler2D colortex0;
uniform sampler2D colortex1;
uniform sampler2D colortex2;
uniform sampler2D depthtex0;
uniform sampler2DShadow shadowtex0;
uniform mat4 gbufferModelViewInverse;
uniform mat4 gbufferProjectionInverse;
uniform mat4 shadowModelView;
uniform mat4 shadowProjection;
uniform vec3 shadowLightPosition;
uniform vec3 fogColor;
uniform float far;
varying vec2 texcoord;

float sunlight(vec3 player, float ndl) {
#ifdef SHADOWS
    vec4 p = shadowProjection * (shadowModelView * vec4(player, 1.0));
    vec3 s = p.xyz * 0.5 + 0.5;
    if (max(abs(p.x), abs(p.y)) > 0.99) return 1.0;
    float sum = 0.0;
    for (int x = -1; x <= 1; x++)
        for (int y = -1; y <= 1; y++)
            sum += shadow2D(shadowtex0, vec3(s.xy + vec2(x, y) / 2048.0, s.z - 0.0006)).x;
    return sum / 9.0;
#else
    return 1.0;
#endif
}

/* RENDERTARGETS: 0 */
void main() {
    vec3 color = texture2D(colortex0, texcoord).rgb;
    float depth = texture2D(depthtex0, texcoord).r;
    if (depth < 1.0) {
        vec4 view = gbufferProjectionInverse * vec4(vec3(texcoord, depth) * 2.0 - 1.0, 1.0);
        view /= view.w;
        vec3 player = (gbufferModelViewInverse * view).xyz;
        vec3 n = normalize(texture2D(colortex1, texcoord).xyz * 2.0 - 1.0);
        vec2 lm = texture2D(colortex2, texcoord).xy;
        float ndl = max(dot(n, normalize(shadowLightPosition)), 0.0);
        vec3 light = vec3(1.0, 0.7, 0.4) * pow(lm.x, 3.0) + vec3(0.35, 0.42, 0.55) * lm.y
            + vec3(1.15, 1.05, 0.9) * ndl * sunlight(player, ndl) * step(0.3, lm.y);
        color *= light;
        color = mix(color, fogColor, smoothstep(far * 0.3, far * 0.65, length(player)));
    }
    gl_FragData[0] = vec4(color, 1.0);
}
