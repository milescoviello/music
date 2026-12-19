#include "VisualizerLibrary.h"

// Paint Mixer: a field of folded colour, like paint being stirred, flowing toward the
// viewer. Each step of the march into it is pushed by the spectrum, so the music bends the
// folds; the colour is the palette looked up by the field's brightness, with a little of
// the field's own colour kept.

static float paintDepth(float3 p, VIZ_INPUTS) {
    p.y += 1.5 * sin(p.x + u.time * 2.);
    p.z += 2. * u.time;
    return length(.1 * sin(p.x / 1.5 + p.y) + cos(p.zzx / 4.)) - .9;
}

// The largest of the three channels, the brightness of a colour in HSV.
static float paintBrightness(float3 c, VIZ_INPUTS) {
    float4 k = float4(0.0, -1.0 / 3.0, 2.0 / 3.0, -1.0);
    float4 p = mix(float4(c.bg, k.wz), float4(c.gb, k.xy), step(c.b, c.g));
    float4 q = mix(float4(p.xyw, c.r), float4(c.r, p.yzx), step(p.x, c.r));
    return q.x;
}

VIZ_FRAGMENT(viz_paint_mixer) {
    float3 ray = .9 - float3(vizPixel(in, u) / .65, 0) / u.resolution.x;
    float3 at = ray;
    for (int i = 0; i < 32; i++) {
        at += paintDepth(at, VIZ_PASS) * ray + firstByte(frequencies, float2(float(i) / float(32), 0)) / 1.2;
    }
    float3 field = abs(paintDepth(at * 1.8, VIZ_PASS) * float3(.3 + sin(at.x) / 3., .1, .1)
                     + paintDepth(at * .5, VIZ_PASS) * float3(.1, .05, 0)) * (9. - at.y / 3.);
    float3 colour = paletteColour(paintBrightness(field, VIZ_PASS)).rgb;
    colour = colour * 0.7 + field * 0.3;
    return toScreen(float4(colour, 1.));
}
