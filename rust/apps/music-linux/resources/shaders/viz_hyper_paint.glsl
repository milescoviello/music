// Hyper Paint: the palette swirled round the centre like paint on a spinning wheel. Bass
// swells the swirl, mids twist and jitter it, treble tightens the ripples and brightens
// everything; it fades out under a round vignette.

vec4 vizMain() {
    vec2 at = gl_FragCoord.xy / u.resolution - 0.5;
    at.x *= u.resolution.x / u.resolution.y;
    float bass = spectrum(0.2);
    float mids = spectrum(0.5);
    float treble = spectrum(0.8);

    float radius = length(at);
    float angle = atan(at.y, at.x);
    float swollen = radius * (1.0 + bass * 0.5);
    angle += sin(swollen * (6.0 + treble * 20.0) - u.time * 2.0 + mids * 5.0) * (0.5 + treble * 2.0);
    vec2 swirled = vec2(cos(angle), sin(angle)) * swollen;
    swirled += vec2(sin(angle * 5.0 + u.time * 4.0), cos(angle * 5.0 - u.time * 4.0)) * mids * 0.1;

    vec3 colour = paletteColour(fract(angle / (2.0 * 3.14159265358) + u.time * 0.1 + bass * 0.2 + mids * 0.2)).rgb;
    float ribbon = sin((swirled.x + swirled.y) * (10.0 + treble * 40.0) + u.time * (3.0 + treble * 10.0)) * 0.5 + 0.5;
    colour *= mix(0.8, 1.2, ribbon * mids);
    colour *= 1.0 + treble * 1.0;
    colour *= ease(0.8, 0.4, radius);
    return toScreen(vec4(colour, 1.0));
}
