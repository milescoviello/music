// Freaqy: the spectrum wrapped into a circle, a solid rosette whose radius at each angle is
// that slice's level, with a faint halo at its rim. The two ends of the spectrum meet at
// the top, blended there so the seam does not jump.

// The spectrum at `x`, its last and first tenths each blended with the other end.
float freaqyAround(float x) {
    if (x > 0.9) {
        return mix(spectrum(x), spectrum(1. - x), (x - 0.9) * 5.);
    } else if (x < 0.1) {
        return mix(spectrum(x), spectrum(1. - x), (0.1 - x) * 5.);
    }
    return spectrum(x);
}

vec4 vizMain() {
    vec2 at = gl_FragCoord.xy / u.resolution;
    at.x *= u.resolution.x / u.resolution.y;
    vec2 fromCentre = vec2(0.5 * u.resolution.x / u.resolution.y, 0.5) - at;
    float around = mod(atan(fromCentre.y, fromCentre.x) / TAU + 0.25, 1.);

    float reach = 0.01 + freaqyAround(1. - around) * 1.4;
    float distance = length(fromCentre);
    vec4 colour = vec4(0);
    colour += ease(reach + 0.005, reach - 0.005, distance);
    colour *= paletteColour(reach * 2.7);
    colour += (ease(reach - 0.03, reach, distance - 0.01) - ease(reach, reach + 0.03, distance - 0.01))
        * paletteColour(.2) * 0.1;
    colour.a = sqrt(length(colour.rgb));
    return toScreen(colour);
}
