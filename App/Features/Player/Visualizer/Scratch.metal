#include "VisualizerLibrary.h"

// Scratch: eleven concentric grooves, like a record's, each with a short arc running round
// it as far as its slice of the spectrum is loud, rounded at both ends. Seen mirrored, so
// the arcs run the other way.

// A round end cap on the groove of radius `radius`, at `turn` of the way round.
static float scratchCap(float2 at, float radius, float turn, VIZ_INPUTS) {
    float2 centre = radius * float2(cos(turn * 2. * 3.14159265358), sin(turn * 2. * 3.14159265358));
    return ease(0.011 + 0.005, 0.011 - 0.005, length(centre - at));
}

static float scratchGroove(float2 at, float ring, float around, VIZ_INPUTS) {
    float radius = 1.0 / 10. / 2.7 * ring + 0.1;
    float slice = 1.0 / (10. - 1.) * ring;
    float distance = length(at);
    float reach = spectrum(slice) * 4. / (slice / 1.3 + 1.);
    float start = max(0., reach - 0.15);

    float lit = 0.;
    if ((around > start && around < reach) || (around + 1. > start && around + 1. < reach)) {
        lit = ease(radius - 0.015, radius - 0.007, distance) - ease(radius + 0.007, radius + 0.015, distance);
    }
    if (reach > 0.) {
        lit = max(lit, scratchCap(at, radius, start + 0.25, VIZ_PASS));
        lit = max(lit, scratchCap(at, radius, reach + 0.25, VIZ_PASS));
    }
    return lit;
}

VIZ_FRAGMENT(viz_scratch) {
    float2 at = vizPixel(in, u) / u.resolution;
    at.x *= u.resolution.x / u.resolution.y;
    at.y -= 0.5;
    at.x -= 0.5 * (u.resolution.x / u.resolution.y);
    at.x *= -1.;
    float around = mod(atan2(at.y, at.x) / (2. * 3.14159265358) - 0.25, 1.);
    float3 colour = float3(0);
    for (float ring = 0.; ring <= 10.; ring += 1.) {
        colour += scratchGroove(at, ring, around, VIZ_PASS) * paletteColour(ring / (10. - 1.)).rgb;
    }
    return toScreen(float4(colour, sqrt(length(colour))));
}
