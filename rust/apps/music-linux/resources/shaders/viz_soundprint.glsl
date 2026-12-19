// Soundprint: the whole track's loudness as a ring of a hundred spokes, from the top round
// clockwise to the end, with a pale spoke beyond the rim marking how far through it is. It
// reads no spectrum, which is why it carries on while paused.

// A spoke from `inner` to `outer`, from `start` round by one spoke's width and a stroke.
float soundprintSpoke(vec2 at, float inner, float outer, float around, float start) {
    float distance = length(at);
    float lit = ease(inner - 0.0025 * 2., inner, distance) - ease(outer - 0.0025 * 2., outer, distance);
    float end = start + (1. / 100.) + 0.0025;
    lit *= ease(start, start + 0.0025, around) - ease(end - 0.0025, end, around);
    return lit;
}

vec4 vizMain() {
    vec2 at = gl_FragCoord.xy / u.resolution;
    at.x *= u.resolution.x / u.resolution.y;
    at.y -= 0.5;
    at.x -= 0.5 * (u.resolution.x / u.resolution.y);
    at.x *= -1.;
    // 0 at the top, round to 1.
    float around = mod(atan(at.y, at.x) / (2. * 3.14159265358) - 0.25, 1.);

    float progressReach = 0.;
    float progressSpoke = ceil(u.progress * 100. / 100.);
    vec4 colour = vec4(0.);
    for (float i = -0.2; i < 100.; i += 1.) {
        float spoke = 1. / 100. * i;
        if (around > spoke - 2. / 100. && around < spoke + 2. / 100.) {
            float level = max(0.01, loudnessAt(spoke));
            float reach = 0.05 + level / 1.9;
            colour += soundprintSpoke(at, 0.05, reach, around, (1. / 100.) * i) * vec4(paletteColour(level * 1.2).rgb, 0.8);
            if (i + 0.2 == progressSpoke) {
                progressReach = reach;
            }
        }
    }
    colour = colour + soundprintSpoke(at, progressReach, 2., around + 0.2 / 100., (1. / 100.) * progressSpoke) * vec4(0.5);
    return toScreen(colour);
}
