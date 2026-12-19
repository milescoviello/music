// The names the programs not yet rewritten on `library.glsl` still call, each through the
// library. Goes when the last of them is rewritten.

#define HALF_PI 1.5707963267948966
#define PI 3.14159265358
#define TWO_PI (2. * 3.141592653589793)

#define FREQ_AMPLITUDE 0
#define FREQ_PEAKS 1

vec4 vizOutput(vec4 colour) {
    return toScreen(colour);
}

float vizSmoothstep(float edge0, float edge1, float x) {
    return ease(edge0, edge1, x);
}

vec3 vizSmoothstep(float edge0, float edge1, vec3 x) {
    return ease(edge0, edge1, x);
}

#define smoothstep vizSmoothstep

float cubicOut(float t) {
    return settle(t);
}

float getFrequencyValue(sampler2D frequencies, float val, int index) {
    return texture(frequencies, vec2(val, float(index))).r;
}

float getTweenedLoudness(sampler2D loudness, float value, float crossfade) {
    float current = texture(loudness, vec2(value, 0.)).r;
    if (crossfade == 1.0) {
        return current;
    }
    float previous = texture(loudness, vec2(value, 1.)).r;
    return mix(previous, current, settle(crossfade));
}

vec4 getTweenedTexture(sampler2D palette, float value, float crossfade) {
    vec4 current = texture(palette, vec2(value, 0.));
    if (crossfade == 1.0) {
        return current;
    }
    vec4 previous = texture(palette, vec2(value, 1.));
    return mix(previous, current, vec4(settle(crossfade)));
}

float vizHighByte(sampler2D source, vec2 uv) {
    return firstByte(source, uv);
}

float getFrequencyValueBilinear(sampler2D frequencies, float val, int index) {
    return spectrumSmooth(val, float(index));
}
