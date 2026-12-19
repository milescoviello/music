// Galaxy: seventy-two out-of-focus discs flung outward from the centre by their slices of
// the spectrum, and twelve beams of light from the middle, seen by a camera circling it all.

// A steady pseudo-random number from `n`. A precise sine: the large factor would carry a
// fast sine's error into where every disc is placed.
float galaxyScatter(float n) {
    float folded = mod(dot(vec2(n, n), vec2(12.9898, 78.233)), 3.14);
    return fract(sin(folded) * 43758.5453);
}

// The point on the beam from `beamStart` to `beamEnd` nearest the ray from `rayStart` to
// `rayEnd`, and in `gap` how far apart they are there (1000 behind the beam's start). The
// beam's direction is taken from the ray's start, as the pictures were made with.
vec3 galaxyNearest(vec3 rayStart, vec3 rayEnd, vec3 beamStart, vec3 beamEnd, out float gap) {
    vec3 along = rayEnd - rayStart;
    vec3 beam = beamEnd - rayStart;
    vec3 between = rayStart - beamStart;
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
    vec3 nearest = (onBeam * beam);
    gap = length(between + (onRay * along) - nearest);
    if (dot(nearest - beamStart, beamEnd - beamStart) < 0.) {
        gap = 1000.;
    }
    return nearest;
}

// A blurred disc of radius `size` at `p`, brighter at its rim, as seen along `ray`.
float galaxyBlurred(vec3 camera, vec3 ray, vec3 p, float size, float blur) {
    float fromRay = length(cross(p - camera, ray));
    float lit = ease(size, size * (1. - blur), fromRay);
    lit *= mix(.25, 1., ease(.95 * size, size, fromRay));
    return lit;
}

vec3 galaxyDisc(vec3 camera, vec3 ray, vec3 p) {
    float fromFocus = abs(15. - length(p - camera));
    float blur = (fromFocus < 4.) ? 0.05 : min(fromFocus / 2., .5);
    float lit = galaxyBlurred(camera, ray, p, .55, blur);
    float brightness = min(length(p) / 1.7, 3.);
    return lit * brightness * paletteColour(length(p - vec3(0, 0, 0)) / 7.0).rgb;
}

vec3 galaxyBeam(vec3 camera, vec3 ray, vec3 start, vec3 direction, vec3 tint) {
    float gap;
    vec3 nearest = galaxyNearest(camera, camera + ray * 100., start, start + direction * 100., gap);
    float fromCentre = length(nearest - vec3(0));
    float fromCamera = length(camera - nearest);
    return tint * (1. - ease(0., 0.03 + fromCentre / 7., gap)) / (1.5 * fromCamera / 2.0);
}

vec4 vizMain() {
    vec3 camera = vec3(sin(u.time) * 10., 0., -10. * cos(u.time));
    vec2 at = gl_FragCoord.xy / u.resolution;
    at -= .5;
    at.x *= u.resolution.x / u.resolution.y;
    vec3 forward = normalize(vec3(0, 0, 0) - camera);
    vec3 right = cross(vec3(0, 1, 0), forward);
    vec3 up = cross(forward, right);
    vec3 ray = normalize(camera + forward + (at.x * right) + (at.y * up) - camera);

    vec3 colour = vec3(0.);
    for (float j = 0.; j < 24. * 3.; j += 1.) {
        float level = spectrum(mod(j, 24.) / 23.);
        vec3 outward = normalize(vec3(galaxyScatter(j) - 0.5, galaxyScatter(j * 3.) - 0.5, galaxyScatter(j * 5.) - 0.5));
        colour += galaxyDisc(camera, ray, outward * level * 15.);
    }
    for (float j = 0.; j < 12.; j += 1.) {
        float level = spectrum(j / (12. - 1.));
        vec3 tint = paletteColour(level + 0.1).rgb;
        level /= 4.;
        float wander = galaxyScatter(j);
        vec3 direction = normalize(vec3(sin(j + wander + level) + .1, cos(j + level) + cos(u.time / 100.) / 3. - .1, wander));
        // Dimmed when it points at the camera, so it does not flash.
        float facing = 1. - ease(-0.1, -0.9, dot(direction, ray));
        colour += facing * galaxyBeam(camera, ray, vec3(0.) + 0.01 * direction, direction, tint) * 1.5;
    }
    return toScreen(vec4(colour, length(colour)));
}
