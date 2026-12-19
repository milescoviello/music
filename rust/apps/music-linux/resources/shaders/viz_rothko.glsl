// Rothko: the palette laid in soft horizontal bands, lifted where the spectrum is loud so
// each band climbs a little, brighter in the loud slices, all under a deep vignette, and
// more see-through the louder it gets.

vec4 vizMain() {
    vec2 at = gl_FragCoord.xy / u.resolution;
    float level = spectrum(at.x);
    vec4 colour = (0.8 + 1.5 * level) * vec4(paletteColour(at.y - level / 4.0).rgb, 1.0);
    colour *= 5.0 * sqrt(at.x * at.y * (1. - at.x) * (1. - at.y));
    colour.a = 0.65 - level / 2.;
    return toScreen(colour);
}
