// Disco Ball: a ball that throws out spikes, round its middle from the spectrum read by
// angle and up and down from the spectrum read by height, breathing with the bass. It is
// found by marching rays toward it, lit from above with a rim in a second palette colour,
// as the camera orbits it.

// How far `p` is from the spiked surface. The bass and mids are the same for the whole
// frame, so they are read once and handed in.
float discoDistance(vec3 p, float bass, float mids) {
    vec3 direction = normalize(p);
    float around = atan(direction.z, direction.x) / (2.0 * 3.14159265358) + 0.5;
    float height = direction.y * 0.5 + 0.5;
    float aroundLevel = spectrum(around);
    float heightLevel = spectrum(height);
    float body = 1.0 + bass * 0.1 + sin(u.time * 0.3) * 0.05;
    float ridges = sin(around * 3.14159265358 * 32.0);
    float outward = aroundLevel * 2.0 + abs(ridges * mids * 0.5);
    float upward = heightLevel * 1.0;
    return length(p) - (body + outward + upward);
}

vec3 discoFacing(vec3 p, float bass, float mids) {
    vec2 e = vec2(0.001, 0.0);
    return normalize(vec3(
        discoDistance(p + e.xyy, bass, mids) - discoDistance(p - e.xyy, bass, mids),
        discoDistance(p + e.yxy, bass, mids) - discoDistance(p - e.yxy, bass, mids),
        discoDistance(p + e.yyx, bass, mids) - discoDistance(p - e.yyx, bass, mids)
    ));
}

vec3 discoShade(vec3 origin, vec3 ray) {
    float bass = spectrum(0.1);
    float mids = spectrum(0.5);
    float depth = 0.0;
    for (int i = 0; i < 100; i++) {
        float gap = discoDistance(origin + ray * depth, bass, mids);
        depth += gap;
        if (depth > 50.0 || abs(gap) < 0.001) break;
    }
    if (depth > 50.0) return vec3(0.0);

    vec3 facing = discoFacing(origin + ray * depth, bass, mids);
    float fromAbove = max(dot(facing, vec3(0, 1, 0)), 0.0);
    float rim = pow(1.0 - dot(facing, -ray), 3.0);
    float hue = fract(u.time * 0.1 + (bass + mids + spectrum(0.9)) / 3.0 * 0.4);
    return mix(paletteColour(hue).rgb * fromAbove, paletteColour(fract(hue + 0.5)).rgb * rim, 0.5);
}

vec4 vizMain() {
    vec2 at = (gl_FragCoord.xy / u.resolution) * 2.0 - 1.0;
    at.x *= u.resolution.x / u.resolution.y;
    vec3 camera = vec3(5.0 * sin(u.time * 0.2), 1.5, 5.0 * cos(u.time * 0.2));
    vec3 forward = normalize(vec3(0.0, 0.0, 0.0) - camera);
    vec3 right = normalize(cross(vec3(0, 1, 0), forward));
    vec3 up = cross(forward, right);
    vec3 ray = normalize(at.x * right + at.y * up + 1.5 * forward);
    return toScreen(vec4(discoShade(camera, ray), 0.5));
}
