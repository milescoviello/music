#include "VisualizerLibrary.h"

// Amnesiac: thirty-two rings of light hanging in space, each lifted by its slice of the
// spectrum, seen by a camera circling them. Finding where a ray meets each ring's disc
// follows Inigo Quilez's disc intersection, under this licence:
//
// The MIT License
// Copyright © 2013 Inigo Quilez
// Permission is hereby granted, free of charge, to any person obtaining a copy of this
// software and associated documentation files (the "Software"), to deal in the Software
// without restriction, including without limitation the rights to use, copy, modify,
// merge, publish, distribute, sublicense, and/or sell copies of the Software, and to
// permit persons to whom the Software is furnished to do so, subject to the following
// conditions: The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software. THE SOFTWARE IS PROVIDED "AS IS",
// WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE
// WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN
// NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR
// OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT
// OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

// Where the ray from `origin` along `ray` meets the plane through `centre` spanned by `side`
// and `up`: how far along it, and the point in the plane's own two directions.
static float3 amnesiacMeet(float3 origin, float3 ray, float3 centre, float3 side, float3 up, VIZ_INPUTS) {
    float3 offset = origin - centre;
    float3 normal = cross(side, up);
    float along = -dot(normal, offset) / dot(ray, normal);
    float across = dot(side, offset + ray * along);
    float upward = dot(up, offset + ray * along);
    return float3(along, upward, across);
}

// Three steady pseudo-random numbers from `n`. A precise sine: the large factors would
// carry a fast sine's error into where every ring is placed.
static float3 amnesiacScatter(float n, VIZ_INPUTS) {
    return fract(precise::sin(float3(n, n + 1.0, n + 2.0)) * float3(43758.5453123, 12578.1459123, 19642.3490423));
}

// A ring's light at `hit` (its distance along the ray, then its point in the disc, and the
// ring's number).
static float3 amnesiacLight(float4 hit, VIZ_INPUTS) {
    float radius = length(hit.yz);
    float turn = atan2(hit.y, hit.z) + 10.0 * (u.time / 5.0 + 1.5 + spectrum(hit.a / float(32)));
    float lobes = sin(3.0 * turn);
    float3 tint = paletteColour(hit.a / float(32)).rgb;
    float3 light = float3(0.0);
    light += tint * 0.4 * (1.0 - ease(0.90, 1.00, radius));
    light += tint * 1.0 * (1.0 - ease(0.00, 0.03, abs(radius - 0.8))) * (0.5 + 0.5 * lobes);
    light += tint * 1.0 * (1.0 - ease(0.00, 0.20, abs(radius - 0.8))) * (0.5 + 0.5 * lobes);
    light += tint * 0.5 * (1.0 - ease(0.05, 0.10, abs(radius - 0.5))) * (0.5 + 0.5 * lobes);
    light += tint * 0.7 * (1.0 - ease(0.00, 0.30, abs(radius - 0.5))) * (0.5 + 0.5 * lobes);
    return light * 0.3;
}

VIZ_FRAGMENT(viz_amnesiac) {
    float2 at = -1.0 + 2.0 * (vizPixel(in, u) / u.resolution);
    at.x *= u.resolution.x / u.resolution.y;

    float3 camera = 2.0 * float3(cos(0.5 * u.time * 1.1), 0.0, sin(0.5 * u.time * 1.1));
    float3 forward = normalize(float3(0.0, 0.0, 0.0) - camera);
    float3 right = normalize(cross(forward, float3(0.0, 1.0, 0.0)));
    float3 up = normalize(cross(right, forward));
    float3 ray = normalize(at.x * right + at.y * up + 1.0 * forward);
    float3 origin = camera * 3.0;

    float3 colour = float3(0.0);
    for (int ring = 0; ring < 32; ring++) {
        float3 centre = 2.5 * (-1.0 + 2.0 * amnesiacScatter(float(ring), VIZ_PASS))
            + float3(0, spectrum(float(ring) / float(32)) * 3.0, 0);
        centre *= 3.0;
        float3 side = normalize(centre.zxy);
        float3 discUp = normalize(cross(side, float3(0.0, 1.0, 0.0)));
        float3 hit = amnesiacMeet(origin, ray, centre, side, discUp, VIZ_PASS);
        hit /= 3.0;
        if (dot(hit.yz, hit.yz) < 1.0 && hit.x > 0.0) {
            colour += amnesiacLight(float4(hit, float(ring)), VIZ_PASS);
        }
    }
    return toScreen(float4(colour, length(colour)));
}
