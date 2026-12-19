#include "VisualizerLibrary.h"

// Galaxy: seventy-two out-of-focus discs flung outward from the centre by their slices of
// the spectrum, and twelve beams of light from the middle, seen by a camera circling it all.

// A steady pseudo-random number from `n`. A precise sine: the large factor would carry a
// fast sine's error into where every disc is placed.
static float galaxyScatter(float n, VIZ_INPUTS) {
    float folded = mod(dot(float2(n, n), float2(12.9898, 78.233)), 3.14);
    return fract(precise::sin(folded) * 43758.5453);
}

// The point on the beam from `beamStart` to `beamEnd` nearest the ray from `rayStart` to
// `rayEnd`, and in `gap` how far apart they are there (1000 behind the beam's start). The
// beam's direction is taken from the ray's start, as the pictures were made with.
static float3 galaxyNearest(float3 rayStart, float3 rayEnd, float3 beamStart, float3 beamEnd, thread float &gap, VIZ_INPUTS) {
    float3 along = rayEnd - rayStart;
    float3 beam = beamEnd - rayStart;
    float3 between = rayStart - beamStart;
    float aa = dot(along, along);
    float ab = dot(along, beam);
    float bb = dot(beam, beam);
    float aw = dot(along, between);
    float bw = dot(beam, between);
    float det = aa * bb - ab * ab;
    float onRay, onBeam;
    if (det < 0.001) {
        onRay = 0.0;
        onBeam = (ab > bb ? aw / ab : bw / bb);
    } else {
        onRay = (ab * bw - bb * aw) / det;
        onBeam = (aa * bw - ab * aw) / det;
    }
    float3 nearest = (onBeam * beam);
    gap = length(between + (onRay * along) - nearest);
    if (dot(nearest - beamStart, beamEnd - beamStart) < 0.) {
        gap = 1000.;
    }
    return nearest;
}

// A blurred disc of radius `size` at `p`, brighter at its rim, as seen along `ray`.
static float galaxyBlurred(float3 camera, float3 ray, float3 p, float size, float blur, VIZ_INPUTS) {
    float fromRay = length(cross(p - camera, ray));
    float lit = ease(size, size * (1. - blur), fromRay);
    lit *= mix(.25, 1., ease(.95 * size, size, fromRay));
    return lit;
}

static float3 galaxyDisc(float3 camera, float3 ray, float3 p, VIZ_INPUTS) {
    float fromFocus = abs(15. - length(p - camera));
    float blur = (fromFocus < 4.) ? 0.05 : min(fromFocus / 2., .5);
    float lit = galaxyBlurred(camera, ray, p, .55, blur, VIZ_PASS);
    float brightness = min(length(p) / 1.7, 3.);
    return lit * brightness * paletteColour(length(p - float3(0, 0, 0)) / 7.0).rgb;
}

static float3 galaxyBeam(float3 camera, float3 ray, float3 start, float3 direction, float3 tint, VIZ_INPUTS) {
    float gap;
    float3 nearest = galaxyNearest(camera, camera + ray * 100., start, start + direction * 100., gap, VIZ_PASS);
    float fromCentre = length(nearest - float3(0));
    float fromCamera = length(camera - nearest);
    return tint * (1. - ease(0., 0.03 + fromCentre / 7., gap)) / (1.5 * fromCamera / 2.0);
}

VIZ_FRAGMENT(viz_galaxy) {
    float3 camera = float3(sin(u.time) * 10., 0., -10. * cos(u.time));
    float2 at = vizPixel(in, u) / u.resolution;
    at -= .5;
    at.x *= u.resolution.x / u.resolution.y;
    float3 forward = normalize(float3(0, 0, 0) - camera);
    float3 right = cross(float3(0, 1, 0), forward);
    float3 up = cross(forward, right);
    float3 ray = normalize(camera + forward + (at.x * right) + (at.y * up) - camera);

    float3 colour = float3(0.);
    for (float j = 0.; j < 24. * 3.; j += 1.) {
        float level = spectrum(mod(j, 24.) / 23.);
        float3 outward = normalize(float3(galaxyScatter(j, VIZ_PASS) - 0.5, galaxyScatter(j * 3., VIZ_PASS) - 0.5, galaxyScatter(j * 5., VIZ_PASS) - 0.5));
        colour += galaxyDisc(camera, ray, outward * level * 15., VIZ_PASS);
    }
    for (float j = 0.; j < 12.; j += 1.) {
        float level = spectrum(j / (12. - 1.));
        float3 tint = paletteColour(level + 0.1).rgb;
        level /= 4.;
        float wander = galaxyScatter(j, VIZ_PASS);
        float3 direction = normalize(float3(sin(j + wander + level) + .1, cos(j + level) + cos(u.time / 100.) / 3. - .1, wander));
        // Dimmed when it points at the camera, so it does not flash.
        float facing = 1. - ease(-0.1, -0.9, dot(direction, ray));
        colour += facing * galaxyBeam(camera, ray, float3(0.) + 0.01 * direction, direction, tint, VIZ_PASS) * 1.5;
    }
    return toScreen(float4(colour, length(colour)));
}
