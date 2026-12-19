// Vertigo: thirty nested triangles, one palette step apart from the outside in, each
// turning on its own sine so they slide against each other, their sides kinked by the
// spectrum read across the screen.

// How much of a triangle's outline is at `at`: `turn` is its rotation, `size` its distance
// from the centre to the middle of a side.
float vertigoOutline(vec2 at, float turn, float size) {
    float distance = length(at);
    float third = (TAU / 3.);
    float angle = turn - atan(at.x, at.y);
    angle = mod(angle + third / 2., third) - third / 2.;
    angle = angle + spectrumSmooth(at.x / 2. + 0.5, 0.) * 1.8;
    float away = min(1.10 + sin(u.time) / 3., 1.45) * 8. * abs(distance * cos(angle) - size);
    return ease(0.09, 0.015, away);
}

vec4 vizMain() {
    vec2 at = (2. * gl_FragCoord.xy - u.resolution) / u.resolution.y;
    vec3 colour = vec3(0.0);
    for (float i = 0.0; i < 30.0; i++) {
        colour += vertigoOutline(at, 1.05 + sin(u.time + i * 0.15), i / 50.) * paletteColour(i / 29.).rgb;
    }
    return toScreen(vec4(colour, sqrt(length(colour))));
}
