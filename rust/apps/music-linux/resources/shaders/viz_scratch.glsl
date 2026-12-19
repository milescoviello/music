// Scratch: eleven concentric grooves, like a record's, each with a short arc running round
// it as far as its slice of the spectrum is loud, rounded at both ends. Seen mirrored, so
// the arcs run the other way.

// A round end cap on the groove of radius `radius`, at `turn` of the way round.
float scratchCap(vec2 at, float radius, float turn) {
    vec2 centre = radius * vec2(cos(turn * 2. * 3.14159265358), sin(turn * 2. * 3.14159265358));
    return ease(0.011 + 0.005, 0.011 - 0.005, length(centre - at));
}

float scratchGroove(vec2 at, float ring, float around) {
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
        lit = max(lit, scratchCap(at, radius, start + 0.25));
        lit = max(lit, scratchCap(at, radius, reach + 0.25));
    }
    return lit;
}

vec4 vizMain() {
    vec2 at = gl_FragCoord.xy / u.resolution;
    at.x *= u.resolution.x / u.resolution.y;
    at.y -= 0.5;
    at.x -= 0.5 * (u.resolution.x / u.resolution.y);
    at.x *= -1.;
    float around = mod(atan(at.y, at.x) / (2. * 3.14159265358) - 0.25, 1.);
    vec3 colour = vec3(0);
    for (float ring = 0.; ring <= 10.; ring += 1.) {
        colour += scratchGroove(at, ring, around) * paletteColour(ring / (10. - 1.)).rgb;
    }
    return toScreen(vec4(colour, sqrt(length(colour))));
}
