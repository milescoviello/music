#include "VisualizerLibrary.h"

// Trails: the last half second of spectrum as rows of square blocks, sixteen to a row, each
// older row smaller, dimmer and further up the screen than the one before, so they recede.

VIZ_FRAGMENT(viz_trails) {
    float2 at = vizPixel(in, u) / u.resolution;
    at.y /= u.resolution.x / u.resolution.y;
    float4 colour = float4(0., 0., 0., 0.1);
    for (float i = 0.; i < 32.; i += 1.) {
        float dim = 1.0 - (i / 32.);
        float lift = i / 32. * 0.7;
        float scale = 1. - (i / 32.);
        float left = (1. - scale) / 2.;
        float right = 1. - (1. - scale) / 2.;
        if (at.x >= left && at.x <= right) {
            float bucket = floor(clamp((at.x - left) / scale, 0., 1.) * 16.) / 16.;
            float blockLeft = left + floor(bucket * 16.) / 16. * scale;
            float size = scale / 16.;
            float row = mod(u.frequencyHistoryIndex - i, 32.) / 32.;
            float top = (firstByte(history, float2(bucket, row)) * 1.5 * scale) / (u.resolution.x / u.resolution.y) + size;
            float4 block = float4(paletteColour(top * 1.8).rgb, 0.9)
                * (ease(at.y, at.y + 0.005, top + lift) - ease(at.y + size, at.y + size + 0.005, top + lift))
                * (ease(blockLeft, blockLeft + 0.005, at.x) - ease(blockLeft + size, blockLeft + size + 0.005, at.x));
            block.a *= pow(dim, 2.);
            block.rgb *= pow(dim, 2.);
            colour = max(colour, block);
        }
    }
    return toScreen(colour);
}
