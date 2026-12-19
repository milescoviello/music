#include "VisualizerLibrary.h"

// Retrospect: a grid of round lights, a column for each slice of the spectrum, lit from the
// bottom up to the column's level like an LED meter. A lit light takes its colour from its
// height, so tall columns reach further along the palette; an unlit one stays a dim grey,
// so the grid shows in silence.

static float retrospectLight(float2 inCell, VIZ_INPUTS) {
    float2 fromMiddle = inCell - float2(.5);
    return 1. - ease(.5 - 0.05, .5 + 0.05, dot(fromMiddle, fromMiddle) * 3.);
}

static float3 retrospectShade(float2 at, float columns, float reach, VIZ_INPUTS) {
    float2 cell = floor(at * columns) / columns;
    float level = spectrum(cell.x * (u.resolution.y / u.resolution.x)) * reach;
    if (level > max(cell.y, 0.05)) {
        return paletteColour(cell.y * 1.7).rgb;
    }
    return float3(.1);
}

VIZ_FRAGMENT(viz_retrospect) {
    float columns = floor(24.0 * u.resolution.x / u.resolution.y);
    float reach = 2.0 * u.resolution.y / u.resolution.x;
    float2 at = vizPixel(in, u) / u.resolution;
    at.y *= u.resolution.y / u.resolution.x;
    float2 inCell = float2(fract(at.x * columns), fract(at.y * columns));
    float4 colour = float4(float3(retrospectLight(inCell, VIZ_PASS)), 0.5);
    colour *= float4(retrospectShade(at, columns, reach, VIZ_PASS), 1.0);
    return toScreen(colour);
}
