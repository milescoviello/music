// Paint Mixer: a field of folded colour, like paint being stirred, flowing toward the
// viewer. Each step of the march into it is pushed by the spectrum, so the music bends the
// folds; the colour is the palette looked up by the field's brightness, with a little of
// the field's own colour kept.

float paintDepth(vec3 p) {
    p.y += 1.5 * sin(p.x + u.time * 2.);
    p.z += 2. * u.time;
    return length(.1 * sin(p.x / 1.5 + p.y) + cos(p.zzx / 4.)) - .9;
}

// The largest of the three channels, the brightness of a colour in HSV.
float paintBrightness(vec3 c) {
    vec4 k = vec4(0.0, -1.0 / 3.0, 2.0 / 3.0, -1.0);
    vec4 p = mix(vec4(c.bg, k.wz), vec4(c.gb, k.xy), step(c.b, c.g));
    vec4 q = mix(vec4(p.xyw, c.r), vec4(c.r, p.yzx), step(p.x, c.r));
    return q.x;
}

vec4 vizMain() {
    vec3 ray = .9 - vec3(gl_FragCoord.xy / .65, 0) / u.resolution.x;
    vec3 at = ray;
    for (int i = 0; i < 32; i++) {
        at += paintDepth(at) * ray + firstByte(frequencies, vec2(float(i) / float(32), 0)) / 1.2;
    }
    vec3 field = abs(paintDepth(at * 1.8) * vec3(.3 + sin(at.x) / 3., .1, .1)
                     + paintDepth(at * .5) * vec3(.1, .05, 0)) * (9. - at.y / 3.);
    vec3 colour = paletteColour(paintBrightness(field)).rgb;
    colour = colour * 0.7 + field * 0.3;
    return toScreen(vec4(colour, 1.));
}
