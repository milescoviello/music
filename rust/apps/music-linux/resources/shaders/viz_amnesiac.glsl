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
vec3 amnesiacMeet(vec3 origin, vec3 ray, vec3 centre, vec3 side, vec3 up) {
    vec3 offset = origin - centre;
    vec3 normal = cross(side, up);
    float along = -dot(normal, offset) / dot(ray, normal);
    float across = dot(side, offset + ray * along);
    float upward = dot(up, offset + ray * along);
    return vec3(along, upward, across);
}

// Three steady pseudo-random numbers from `n`. A precise sine: the large factors would
// carry a fast sine's error into where every ring is placed.
vec3 amnesiacScatter(float n) {
    return fract(sin(vec3(n, n + 1.0, n + 2.0)) * vec3(43758.5453123, 12578.1459123, 19642.3490423));
}

// A ring's light at `hit` (its distance along the ray, then its point in the disc, and the
// ring's number).
vec3 amnesiacLight(vec4 hit) {
    float radius = length(hit.yz);
    float turn = atan(hit.y, hit.z) + 10.0 * (u.time / 5.0 + 1.5 + spectrum(hit.a / float(32)));
    float lobes = sin(3.0 * turn);
    vec3 tint = paletteColour(hit.a / float(32)).rgb;
    vec3 light = vec3(0.0);
    light += tint * 0.4 * (1.0 - ease(0.90, 1.00, radius));
    light += tint * 1.0 * (1.0 - ease(0.00, 0.03, abs(radius - 0.8))) * (0.5 + 0.5 * lobes);
    light += tint * 1.0 * (1.0 - ease(0.00, 0.20, abs(radius - 0.8))) * (0.5 + 0.5 * lobes);
    light += tint * 0.5 * (1.0 - ease(0.05, 0.10, abs(radius - 0.5))) * (0.5 + 0.5 * lobes);
    light += tint * 0.7 * (1.0 - ease(0.00, 0.30, abs(radius - 0.5))) * (0.5 + 0.5 * lobes);
    return light * 0.3;
}

vec4 vizMain() {
    vec2 at = -1.0 + 2.0 * (gl_FragCoord.xy / u.resolution);
    at.x *= u.resolution.x / u.resolution.y;

    vec3 camera = 2.0 * vec3(cos(0.5 * u.time * 1.1), 0.0, sin(0.5 * u.time * 1.1));
    vec3 forward = normalize(vec3(0.0, 0.0, 0.0) - camera);
    vec3 right = normalize(cross(forward, vec3(0.0, 1.0, 0.0)));
    vec3 up = normalize(cross(right, forward));
    vec3 ray = normalize(at.x * right + at.y * up + 1.0 * forward);
    vec3 origin = camera * 3.0;

    vec3 colour = vec3(0.0);
    for (int ring = 0; ring < 32; ring++) {
        vec3 centre = 2.5 * (-1.0 + 2.0 * amnesiacScatter(float(ring)))
            + vec3(0, spectrum(float(ring) / float(32)) * 3.0, 0);
        centre *= 3.0;
        vec3 side = normalize(centre.zxy);
        vec3 discUp = normalize(cross(side, vec3(0.0, 1.0, 0.0)));
        vec3 hit = amnesiacMeet(origin, ray, centre, side, discUp);
        hit /= 3.0;
        if (dot(hit.yz, hit.yz) < 1.0 && hit.x > 0.0) {
            colour += amnesiacLight(vec4(hit, float(ring)));
        }
    }
    return toScreen(vec4(colour, length(colour)));
}
