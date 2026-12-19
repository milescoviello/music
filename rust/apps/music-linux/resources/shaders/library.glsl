// What every visualiser program is drawn with: the inputs the app gives each frame, and the
// few reads and steps the programs share. The renderer puts the version line in front
// (GLSL 1.50 on desktop GL, ES 3.00 on GLES) and the program after; the program defines
// `vizMain`, which returns the pixel's colour.
//
// The spectrum, loudness and palette arrive as small textures: half floats for the first
// two, so a plain `.r` read is the value, and RGBA8 for the palette. Each has two rows,
// the current one first; the second is the spectrum's peaks, and the loudness and palette
// of the track before, for the second after a track change.

precision highp float;
precision highp int;
precision highp sampler2D;

struct VisualizerUniforms {
    vec2 resolution;
    float time;
    float progress;
    // 0 to 1 over the second after a track change, 1 otherwise.
    float crossfade;
    float pixelRatio;
    float frequencyHistoryIndex;
};

uniform VisualizerUniforms u;
uniform sampler2D palette;
uniform sampler2D frequencies;
uniform sampler2D loudness;
uniform sampler2D history;

out vec4 vizFragColour;

const float TAU = 2. * 3.141592653589793;

// The colour as the screen takes it: clamped, and premultiplied the way GTK composites a
// GL area, with the alpha applied to itself as well (the programs were tuned against a
// canvas blended at SRC_ALPHA, ONE_MINUS_SRC_ALPHA for colour and alpha alike).
vec4 toScreen(vec4 colour) {
    vec4 c = clamp(colour, 0.0, 1.0);
    return vec4(c.rgb * c.a, c.a * c.a);
}

// From 0 below `from` to 1 past `to`, eased at both ends. Written out rather than GLSL's
// smoothstep, as the programs often give the edges reversed (1 inside, 0 outside), which
// smoothstep leaves undefined; this formula is what drivers answer for it.
float ease(float from, float to, float x) {
    float t = clamp((x - from) / (to - from), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

vec3 ease(float from, float to, vec3 x) {
    vec3 t = clamp((x - from) / (to - from), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

// Fast at first, settling at 1.
float settle(float t) {
    float f = t - 1.0;
    return f * f * f + 1.0;
}

// The spectrum at `x` (0 is the lowest band, 1 the highest): its level, or its peak.
float spectrum(float x) {
    return texture(frequencies, vec2(x, 0.)).r;
}

float spectrumPeak(float x) {
    return texture(frequencies, vec2(x, 1.)).r;
}

// The spectrum's row `row` between the two nearest bands, mixed by hand from two reads at
// their centres rather than by the texture's own filtering.
float spectrumSmooth(float x, float row) {
    float position = x * 64. - 0.5;
    float band = floor(position);
    float between = fract(position);
    float below = texture(frequencies, vec2((band + 0.5) / 64., row)).r;
    float above = texture(frequencies, vec2((band + 1.5) / 64., row)).r;
    return mix(below, above, between);
}

// The palette at `x`, and the loudness at `x`, moving from the last track's to this one's
// while a track change settles.
vec4 paletteColour(float x) {
    vec4 now = texture(palette, vec2(x, 0.));
    if (u.crossfade == 1.0) {
        return now;
    }
    vec4 before = texture(palette, vec2(x, 1.));
    return mix(before, now, vec4(settle(u.crossfade)));
}

float loudnessAt(float x) {
    float now = texture(loudness, vec2(x, 0.)).r;
    if (u.crossfade == 1.0) {
        return now;
    }
    float before = texture(loudness, vec2(x, 1.)).r;
    return mix(before, now, settle(u.crossfade));
}

// A texture read as if each texel held only its first byte, floor(v × 255) / 255, and then
// filtered: the two programs that were tuned against byte-packed spectra read it this way,
// and filtering first and cutting to a byte after gives a different number.
float firstByte(sampler2D source, vec2 uv) {
    vec2 size = vec2(textureSize(source, 0));
    vec2 st = uv * size - 0.5;
    vec2 base = floor(st);
    vec2 f = st - base;
    ivec2 last = ivec2(size) - 1;
    ivec2 i0 = clamp(ivec2(base), ivec2(0), last);
    ivec2 i1 = clamp(ivec2(base) + 1, ivec2(0), last);
    float q00 = floor(texelFetch(source, ivec2(i0.x, i0.y), 0).r * 255.) / 255.;
    float q10 = floor(texelFetch(source, ivec2(i1.x, i0.y), 0).r * 255.) / 255.;
    float q01 = floor(texelFetch(source, ivec2(i0.x, i1.y), 0).r * 255.) / 255.;
    float q11 = floor(texelFetch(source, ivec2(i1.x, i1.y), 0).r * 255.) / 255.;
    return mix(mix(q00, q10, f.x), mix(q01, q11, f.x), f.y);
}

vec4 vizMain();

void main() {
    vizFragColour = vizMain();
}
