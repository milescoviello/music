// Neutrona: twelve glowing lines stacked up the screen and rippling, each riding on the
// one below it, wobbling faster the louder its own pair of bands.

// Line `line`'s pair of bands, added.
float neutronaLoudness(int line) {
    float sum = 0.0;
    float step = 1.0 / (float(12) * 2.);
    float where = float(line + 1) / float(12 + 1);
    sum += spectrum(where);
    sum += spectrum(where + step);
    return sum;
}

vec4 vizMain() {
    vec2 at = -3.0 + 3.0 * (gl_FragCoord.xy / u.resolution * 2.0);
    vec3 colour = vec3(0.0);
    for (int line = 0; line < 12; line++) {
        float i = float(line);
        float loud = neutronaLoudness(line);
        at.y += (0.15 * sin(at.x + i / float(12 - 1) - u.time * 0.8)) + 0.1 * sin(at.x * 7.0 * loud);
        float glow = clamp(0.15 / pow(abs(at.y), 0.5), 0., 1.);
        colour = max(colour, glow * paletteColour(float(i) / float(12)).rgb);
    }
    return toScreen(vec4(colour, length(colour)));
}
