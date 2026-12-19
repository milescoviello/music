// Snowflake: an eight-petalled flower in the palette's colours, turning and breathing with
// time, its petals deepened outward by the spectrum read along the radius and swayed by
// the spectrum read across.

vec4 vizMain() {
    float aspect = u.resolution.x / u.resolution.y;
    vec2 at = gl_FragCoord.xy / u.resolution;
    at.x *= aspect;
    at.y -= 0.5;
    at.x -= 0.5 * aspect;
    float outward = spectrumSmooth(length(at), 0.);
    float across = spectrumSmooth(at.x + 0.5, 0.);

    vec2 p = at * 3.000;
    // Measured from the vertical: x first.
    float angle = atan(p.x, p.y);
    float radius = length(p);
    float petal = (sin(abs(2. * sin(radius + across - u.time / 3.) - (sin(u.time)))))
        - (-outward * 1.2 + 0.8) * abs(sin(angle * 4. - u.time) * sin(radius));
    vec3 colour = paletteColour(petal).rgb;
    return toScreen(length(vec4(petal, petal * petal, .6, 0.)) * vec4(colour, sqrt(length(colour))));
}
