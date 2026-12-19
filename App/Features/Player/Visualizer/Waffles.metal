#include "VisualizerLibrary.h"

// Waffles: a ball whose skin is a grid of moving bumps, like a waffle, raised round its
// circumference by the spectrum, found by marching rays into it and lit by one point light
// with a sharp highlight; each bump is coloured by how high it stands.

// How far the skin is raised at `p` at `time`: two grids of bumps moving at their own
// speeds, scaled by the spectrum read round the ball. The time comes in as a value rather
// than from `u`: read from `u` here, the compiler orders the sums differently and the
// march lands on other pixels.
static float wafflesRaise(float3 p, float time, VIZ_INPUTS) {
    float round = mod((atan2(p.x + 0.5, p.z) + 3.14159265358) / 3.14159265358 / 2., 1.0);
    float level = spectrumSmooth(round, 0.) + 0.03;
    return -(level * 8. * (0.5 + sin(p.x * 16. + time * 0.57) * cos(p.y * 16. + time * 2.17) * sin(p.z * 16. - time * 1.31)
                           + 0.5 * sin(p.x * 32. + time * 0.07) * cos(p.y * 32. + time * 2.11) * sin(p.z * 32. - time * 1.23)));
}

// How far `p` is from the skin: a ball of radius 2.4 at depth 3, with the bumps on it.
static float wafflesDistance(float3 p, VIZ_INPUTS) {
    return (length(p - float3(0., 0., 3.)) - 2.4) + 0.04 * wafflesRaise(p, u.time, VIZ_PASS);
}

static float3 wafflesFacing(float3 p, VIZ_INPUTS) {
    return normalize(float3(
        wafflesDistance(float3(p.x + 0.005, p.y, p.z), VIZ_PASS) - wafflesDistance(float3(p.x - 0.005, p.y, p.z), VIZ_PASS),
        wafflesDistance(float3(p.x, p.y + 0.005, p.z), VIZ_PASS) - wafflesDistance(float3(p.x, p.y - 0.005, p.z), VIZ_PASS),
        wafflesDistance(float3(p.x, p.y, p.z + 0.005), VIZ_PASS) - wafflesDistance(float3(p.x, p.y, p.z - 0.005), VIZ_PASS)
    ));
}

// How far along `ray` the skin is, or `far` when the ray misses it.
static float wafflesReach(float3 origin, float3 ray, float far, VIZ_INPUTS) {
    float gap = 1e4;
    float depth = 0.0;
    for (int i = 0; i < 128; i++) {
        gap = wafflesDistance(origin + ray * depth, VIZ_PASS);
        if ((gap < 0.005) || (depth >= far)) {
            break;
        }
        depth += gap * 0.5;
    }
    if (gap >= 0.005) {
        depth = far;
    } else {
        depth += gap;
    }
    return depth;
}

VIZ_FRAGMENT(viz_waffles) {
    float2 screen = (2.0 * vizPixel(in, u) / u.resolution - 1.0) * float2(u.resolution.x / u.resolution.y, 1.0);
    float3 camera = float3(0., 0., -0.8);
    float3 forward = normalize(float3(0., 0., 0.) - camera);
    float3 right = normalize(float3(forward.z, 0., -forward.x));
    float3 up = normalize(cross(forward, right));
    float3 ray = normalize(forward + 0.5 * screen.x * right + 0.5 * screen.y * up);

    float depth = wafflesReach(camera, ray, 10.0, VIZ_PASS);
    if (depth >= 10.0) {
        return toScreen(float4(0.));
    }
    float3 surface = camera + ray * depth;
    float3 facing = wafflesFacing(surface, VIZ_PASS);

    float3 toLight = float3(0.5, 0.5, -1.) - surface;
    float lightDistance = length(toLight);
    toLight /= lightDistance;
    float falloff = min(1.0 / (0.25 * lightDistance * lightDistance), 1.0);
    float3 tint = paletteColour(clamp(abs(wafflesRaise(surface, u.time, VIZ_PASS) / 4.0), 0., 1.)).rgb;
    float diffuse = max(0.0, dot(facing, toLight));
    float highlight = pow(max(0.0, dot(reflect(-toLight, facing), normalize(camera - surface))), 75.0);

    float3 colour = float3(1) * facing.y * 0.1;
    colour += (tint * (diffuse * 0.8 + .5) + highlight * 0.4) * float3(1., 0.97, 0.92) * falloff;
    colour = clamp(colour, 0.0, 1.0);
    return toScreen(float4(colour, sqrt(length(colour))));
}
