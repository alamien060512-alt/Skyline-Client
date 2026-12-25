#define SHADOWS // Sun shadows
#define SATURATION 1.2 // [0.0 0.8 1.0 1.2 1.5] Colour intensity
//#define VIGNETTE
const int shadowMapResolution = 2048; // [1024 2048 4096]
const float shadowDistance = 96.0;
/*
const int colortex0Format = RGBA16F;
*/
#define max3(v) max(v.r, max(v.g, v.b))
