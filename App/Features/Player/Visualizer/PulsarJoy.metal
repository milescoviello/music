#include "VisualizerLibrary.h"

// Pulsar Joy: the last half second of spectrum as thirty-one stacked white lines, the
// newest at the bottom, each humped in the middle, the farther ones dimmer; a nearer line
// hides what is behind it.

VIZ_FRAGMENT(viz_pulsar_joy) {
    float2 at = vizPixel(in, u) / u.resolution;
    at.y /= u.resolution.x / u.resolution.y;
    float4 colour = float4(0.);
    bool hidden = false;
    for (float i = 0.; i < 32. - 1.; i += 1.) {
        float dim = 1.0 - (i / 32. / 1.2);
        float base = i / 32. * 0.7 + 0.01 - 0.003 * i;
        if (!hidden) {
            float row = mod(u.frequencyHistoryIndex - i, 32.) / 32.;
            float hump = history.sample(vizLinear, float2(at.x, row)).r * pow(0.5 - abs(at.x - 0.5), 1.7) * 3.;
            float line = base + hump;
            colour = float4(ease(line - .005, line, at.y) - ease(line, line + .005, at.y));
            colour.a = colour.a * dim;
            hidden = at.y < (base + hump + .005);
        }
    }
    return toScreen(colour);
}
