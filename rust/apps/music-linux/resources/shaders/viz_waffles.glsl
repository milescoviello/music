// Waffles: a ball whose skin is a grid of moving bumps, like a waffle, raised round its
// circumference by the spectrum, found by marching rays into it and lit by one point light
// with a sharp highlight; each bump is coloured by how high it stands.

// How far the skin is raised at `p`: two grids of bumps moving at their own speeds, scaled
// by the spectrum read round the ball.
float wafflesRaise(vec3 p) {
    float round = mod((atan(p.x + 0.5, p.z) + 3.14159265358) / 3.14159265358 / 2., 1.0);
    float level = spectrumSmooth(round, 0.) + 0.03;
    return -(level * 8. * (0.5 + sin(p.x * 16. + u.time * 0.57) * cos(p.y * 16. + u.time * 2.17) * sin(p.z * 16. - u.time * 1.31)
                           + 0.5 * sin(p.x * 32. + u.time * 0.07) * cos(p.y * 32. + u.time * 2.11) * sin(p.z * 32. - u.time * 1.23)));
}

// How far `p` is from the skin: a ball of radius 2.4 at depth 3, with the bumps on it.
float wafflesDistance(vec3 p) {
    return (length(p - vec3(0., 0., 3.)) - 2.4) + 0.04 * wafflesRaise(p);
}

vec3 wafflesFacing(vec3 p) {
    return normalize(vec3(
        wafflesDistance(vec3(p.x + 0.005, p.y, p.z)) - wafflesDistance(vec3(p.x - 0.005, p.y, p.z)),
        wafflesDistance(vec3(p.x, p.y + 0.005, p.z)) - wafflesDistance(vec3(p.x, p.y - 0.005, p.z)),
        wafflesDistance(vec3(p.x, p.y, p.z + 0.005)) - wafflesDistance(vec3(p.x, p.y, p.z - 0.005))
    ));
}

// How far along `ray` the skin is, or `far` when the ray misses it.
float wafflesReach(vec3 origin, vec3 ray, float far) {
    float gap = 1e4;
    float depth = 0.0;
    for (int i = 0; i < 128; i++) {
        gap = wafflesDistance(origin + ray * depth);
        if ((gap < 0.005) || (depth >= far)) {
            break;
        }
        depth += gap * 0.5;
    }
    if (gap >= 0.005) {
        depth = far;
    } else {
        depth += gap;
    }
    return depth;
}

vec4 vizMain() {
    vec2 screen = (2.0 * gl_FragCoord.xy / u.resolution - 1.0) * vec2(u.resolution.x / u.resolution.y, 1.0);
    vec3 camera = vec3(0., 0., -0.8);
    vec3 forward = normalize(vec3(0., 0., 0.) - camera);
    vec3 right = normalize(vec3(forward.z, 0., -forward.x));
    vec3 up = normalize(cross(forward, right));
    vec3 ray = normalize(forward + 0.5 * screen.x * right + 0.5 * screen.y * up);

    float depth = wafflesReach(camera, ray, 10.0);
    if (depth >= 10.0) {
        return toScreen(vec4(0.));
    }
    vec3 surface = camera + ray * depth;
    vec3 facing = wafflesFacing(surface);

    vec3 toLight = vec3(0.5, 0.5, -1.) - surface;
    float lightDistance = length(toLight);
    toLight /= lightDistance;
    float falloff = min(1.0 / (0.25 * lightDistance * lightDistance), 1.0);
    vec3 tint = paletteColour(clamp(abs(wafflesRaise(surface) / 4.0), 0., 1.)).rgb;
    float diffuse = max(0.0, dot(facing, toLight));
    float highlight = pow(max(0.0, dot(reflect(-toLight, facing), normalize(camera - surface))), 75.0);

    vec3 colour = vec3(1) * facing.y * 0.1;
    colour += (tint * (diffuse * 0.8 + .5) + highlight * 0.4) * vec3(1., 0.97, 0.92) * falloff;
    colour = clamp(colour, 0.0, 1.0);
    return toScreen(vec4(colour, sqrt(length(colour))));
}
