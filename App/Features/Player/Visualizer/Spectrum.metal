#include "VisualizerLibrary.h"

// Spectrum: one bar for each slice of the spectrum, about 25 to a square, its colour
// climbing the palette with its height, and a faint line above it where the slice last
// peaked.

VIZ_FRAGMENT(viz_spectrum) {
    float2 at = vizPixel(in, u) / u.resolution;
    // How soft a bar's sides are, and half the gap between bars: a fixed share of a
    // 250-pixel width, so it scales with the size drawn at.
    float soft = 0.003 * 250.0 / u.resolution.x;
    float bars = floor(25.0 * u.resolution.x / u.resolution.y);
    float slice = floor(at.x * bars) / bars;
    float level = spectrum(slice) * 1.7;
    float peak = max(spectrumPeak(slice) * 1.7, level);

    float4 colour = float4(0.);
    if (peak > 0.01) {
        colour = 0.5 * float4(ease(peak - 0.005, peak, at.y) - ease(peak, peak + 0.005, at.y));
    }
    if (at.y < level) {
        float halfWidth = 1.0 / bars - soft;
        float inside = 1. - ease(halfWidth - soft, halfWidth + soft, abs(at.x - slice));
        colour = float4(paletteColour(at.y * (1.8/3.0) + 0.3).rgb, 1) * inside;
    }
    return toScreen(colour);
}
