#include "VisualizerLibrary.h"

// Strings: twenty sine waves across the screen, one for each slice of the spectrum, each as
// tall as its slice is loud; the lowest move fastest and the highest are thinnest, and the
// treble always gets the brighter end of the palette. Where they cross, the brightest wins.

VIZ_FRAGMENT(viz_strings) {
    float2 at = vizPixel(in, u) / u.resolution;
    float3 colour = float3(0.0);
    float direction = 1.0;
    float start = 0.0;
    if (length(paletteColour(0.0).rgb) > length(paletteColour(1.0).rgb)) {
        direction = -1.0;
        start = 1.0;
    }
    for (int line = 0; line < 20; line++) {
        float i = float(line);
        float level = spectrum(i / float(20));
        float thickness = clamp(float(0.03) - i / float(20) / 30.0, 0.025, 1.0);
        float speed = line < 5 ? 2.0 : (line < 15 ? 1.5 : 1.1);
        float height = sin(at.x * 2.1 * (i + 1.) / 1.1 + u.time * speed) * pow(level, 0.9) + 0.5;
        float glow = ease(height - thickness, height, at.y) - ease(height, height + thickness, at.y);
        float3 tint = paletteColour(start + direction * float(i) / float(20)).rgb;
        colour = max(colour, glow * tint * (level / 10.0 + 0.98));
    }
    return toScreen(float4(colour, length(colour)));
}
