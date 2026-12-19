// Aurora: 64 bars round a circle, each a short ring segment pushed out by its slice of the
// spectrum and thicker the louder it is, with a thinner ring beyond it at the slice's
// peak; the colours turn slowly round the palette.

// A soft ring of half-width `width` at radius `ring`, edged over one pixel.
float auroraRing(float radius, float ring, float width) {
    float pixel = 1.0 / u.resolution.x;
    return ease(width + pixel, width - pixel, abs(radius - ring));
}

float auroraCurve(float x) {
    return x * x * (3.0 - 2.0 * x);
}

vec4 vizMain() {
    vec2 at = gl_FragCoord.xy / u.resolution - 0.5;
    at.x *= u.resolution.x / u.resolution.y;
    float angle = atan(at.y, at.x);
    float radius = length(at);
    float slice = (floor((angle + 3.14159265358) / (2.0 * 3.14159265358) * 64.0) + 0.5) / 64.0;
    float level = spectrum(slice);
    float peak = spectrumPeak(slice);

    float levelRing = mix(0.10, 0.85, auroraCurve(level));
    float peakRing = mix(0.10, 0.95, auroraCurve(peak));
    float width = 3.0 / 64.0 * 0.8;
    float levelMask = auroraRing(radius, levelRing, width * (0.5 + level * 0.5));
    float peakMask = auroraRing(radius, peakRing, width * (0.3 + peak * 0.2)) * step(levelRing + 0.02, peakRing);

    float hue = fract(slice + u.time * 0.05);
    vec3 colour = mix(vec3(0, 0, 0), paletteColour(hue).rgb, levelMask);
    colour = mix(colour, paletteColour(fract(hue + 0.3)).rgb, peakMask);
    return toScreen(vec4(colour, sqrt(length(colour))));
}
