// Retrospect: a grid of round lights, a column for each slice of the spectrum, lit from the
// bottom up to the column's level like an LED meter. A lit light takes its colour from its
// height, so tall columns reach further along the palette; an unlit one stays a dim grey,
// so the grid shows in silence.

float retrospectLight(vec2 inCell) {
    vec2 fromMiddle = inCell - vec2(.5);
    return 1. - ease(.5 - 0.05, .5 + 0.05, dot(fromMiddle, fromMiddle) * 3.);
}

vec3 retrospectShade(vec2 at, float columns, float reach) {
    vec2 cell = floor(at * columns) / columns;
    float level = spectrum(cell.x * (u.resolution.y / u.resolution.x)) * reach;
    if (level > max(cell.y, 0.05)) {
        return paletteColour(cell.y * 1.7).rgb;
    }
    return vec3(.1);
}

vec4 vizMain() {
    float columns = floor(24.0 * u.resolution.x / u.resolution.y);
    float reach = 2.0 * u.resolution.y / u.resolution.x;
    vec2 at = gl_FragCoord.xy / u.resolution;
    at.y *= u.resolution.y / u.resolution.x;
    vec2 inCell = vec2(fract(at.x * columns), fract(at.y * columns));
    vec4 colour = vec4(vec3(retrospectLight(inCell)), 0.5);
    colour *= vec4(retrospectShade(at, columns, reach), 1.0);
    return toScreen(colour);
}
