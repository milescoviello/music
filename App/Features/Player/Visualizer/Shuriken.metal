#include "VisualizerLibrary.h"

// Shuriken: glowing rings rippling out from the centre, bent into six blades by the
// spectrum read along the radius, so loud bands warp them into a throwing star.

VIZ_FRAGMENT(viz_shuriken) {
    float2 at = vizPixel(in, u) / u.resolution;
    at.x *= u.resolution.x / u.resolution.y;
    float2 fromCentre = float2(0.5 * u.resolution.x / u.resolution.y, 0.5) - at;
    // Around the centre, 0 to 1.
    float around = atan2(fromCentre.y, fromCentre.x) / TAU + 0.5;
    float radius = length(fromCentre);
    radius -= sin(15.0 * (0.5 - spectrumSmooth(radius, 0.)) + around * TAU * 6.0) / 30.0;
    float glow = 1.5 / sqrt(abs(sin(radius * 25.0 - u.time)));
    float3 colour = paletteColour(length(fromCentre) * 1.5).rgb * 0.2;
    return toScreen(float4(colour * float3(glow), sqrt(length(colour * float3(glow)))));
}
