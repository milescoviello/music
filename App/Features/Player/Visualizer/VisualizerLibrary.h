// What every visualiser program is drawn with: the inputs the renderer gives each frame,
// and the few reads and steps the programs share. The same programs, the same helpers and
// the same maths as the desktop's GLSL ones (rust/apps/music-linux/resources/shaders).
//
// The spectrum, loudness and palette arrive as small textures: half floats for the first
// two, so a plain `.r` read is the value, and RGBA8 for the palette. Each has two rows,
// the current one first; the second is the spectrum's peaks, and the loudness and palette
// of the track before, for the second after a track change.
//
// Metal has no globals, so a program's helpers take the frame's inputs as parameters:
// declared with `VIZ_INPUTS`, called with `VIZ_PASS`. The shared reads (`spectrum`,
// `paletteColour`, ...) are written as in the GLSL and pick the inputs up from there.

#ifndef VisualizerLibrary_h
#define VisualizerLibrary_h

#include <metal_stdlib>
using namespace metal;

// Field for field with `VisualizerUniforms` in VisualizerRenderer.swift.
struct VisualizerUniforms {
    float2 resolution;
    float time;
    float progress;
    // 0 to 1 over the second after a track change, 1 otherwise.
    float crossfade;
    float pixelRatio;
    float frequencyHistoryIndex;
    float unused;
};

struct VisualizerVertexOut {
    float4 position [[position]];
};

// Every program's entry point; the renderer binds the uniforms and textures to these slots.
#define VIZ_FRAGMENT(name) \
    fragment float4 name(VisualizerVertexOut in [[stage_in]], \
                         constant VisualizerUniforms &u [[buffer(0)]], \
                         texture2d<float> palette [[texture(0)]], \
                         texture2d<float> frequencies [[texture(1)]], \
                         texture2d<float> loudness [[texture(2)]], \
                         texture2d<float> history [[texture(3)]])

#define VIZ_INPUTS constant VisualizerUniforms &u, texture2d<float> palette, texture2d<float> frequencies, \
    texture2d<float> loudness, texture2d<float> history
#define VIZ_PASS u, palette, frequencies, loudness, history

// The textures are read clamped, linearly filtered but for the loudness, which is in steps.
constexpr sampler vizLinear(coord::normalized, address::clamp_to_edge, filter::linear);
constexpr sampler vizNearest(coord::normalized, address::clamp_to_edge, filter::nearest);

constant float TAU = 2. * 3.141592653589793;

// The pixel's position from the bottom left, as the programs measure it (Metal's starts at
// the top left).
inline float2 vizPixel(VisualizerVertexOut in, constant VisualizerUniforms &u) {
    return float2(in.position.x, u.resolution.y - in.position.y);
}

// The colour as the screen takes it: clamped, and premultiplied, with the alpha applied to
// itself as well (the programs were tuned against a canvas blended at SRC_ALPHA,
// ONE_MINUS_SRC_ALPHA for colour and alpha alike).
inline float4 toScreen(float4 colour) {
    float4 c = saturate(colour);
    return float4(c.rgb * c.a, c.a * c.a);
}

// Floored, as GLSL's mod is; Metal's fmod truncates, which differs below zero.
inline float mod(float x, float y) {
    return x - y * floor(x / y);
}

inline float3 mod(float3 x, float3 y) {
    return x - y * floor(x / y);
}

// From 0 below `from` to 1 past `to`, eased at both ends; by its formula, so edges given
// reversed (1 inside, 0 outside) work too, which Metal's smoothstep leaves undefined.
inline float ease(float from, float to, float x) {
    float t = clamp((x - from) / (to - from), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

inline float3 ease(float from, float to, float3 x) {
    float3 t = clamp((x - from) / (to - from), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

// Fast at first, settling at 1.
inline float settle(float t) {
    float f = t - 1.0;
    return f * f * f + 1.0;
}

inline float vizSpectrum(texture2d<float> frequencies, float x) {
    return frequencies.sample(vizLinear, float2(x, 0.)).r;
}

inline float vizSpectrumPeak(texture2d<float> frequencies, float x) {
    return frequencies.sample(vizLinear, float2(x, 1.)).r;
}

// Row `row` between the two nearest bands, mixed by hand from two reads at their centres.
// The position is found on the texture's both axes at once: written for x alone, the
// compiler folds it into the caller's arithmetic and rounds differently.
inline float vizSpectrumSmooth(texture2d<float> frequencies, float x, float row) {
    float2 texel = float2(x, row) * float2(64., 2.) - 0.5;
    float2 band = floor(texel);
    float2 between = fract(texel);
    float below = frequencies.sample(vizLinear, float2((band.x + 0.5) / 64., row)).r;
    float above = frequencies.sample(vizLinear, float2((band.x + 1.5) / 64., row)).r;
    return mix(below, above, between.x);
}

inline float4 vizPaletteColour(texture2d<float> palette, float crossfade, float x) {
    float4 now = palette.sample(vizLinear, float2(x, 0.));
    if (crossfade == 1.0) {
        return now;
    }
    float4 before = palette.sample(vizLinear, float2(x, 1.));
    return mix(before, now, float4(settle(crossfade)));
}

inline float vizLoudnessAt(texture2d<float> loudness, float crossfade, float x) {
    float now = loudness.sample(vizNearest, float2(x, 0.)).r;
    if (crossfade == 1.0) {
        return now;
    }
    float before = loudness.sample(vizNearest, float2(x, 1.)).r;
    return mix(before, now, settle(crossfade));
}

// A texture read as if each texel held only its first byte, floor(v × 255) / 255, and then
// filtered: the two programs tuned against byte-packed spectra read it this way.
inline float firstByte(texture2d<float> source, float2 uv) {
    float2 size = float2(source.get_width(), source.get_height());
    float2 st = uv * size - 0.5;
    float2 base = floor(st);
    float2 f = st - base;
    int2 last = int2(size) - 1;
    int2 i0 = clamp(int2(base), int2(0), last);
    int2 i1 = clamp(int2(base) + 1, int2(0), last);
    float q00 = floor(source.read(uint2(i0.x, i0.y)).r * 255.) / 255.;
    float q10 = floor(source.read(uint2(i1.x, i0.y)).r * 255.) / 255.;
    float q01 = floor(source.read(uint2(i0.x, i1.y)).r * 255.) / 255.;
    float q11 = floor(source.read(uint2(i1.x, i1.y)).r * 255.) / 255.;
    return mix(mix(q00, q10, f.x), mix(q01, q11, f.x), f.y);
}

#define spectrum(x) vizSpectrum(frequencies, x)
#define spectrumPeak(x) vizSpectrumPeak(frequencies, x)
#define spectrumSmooth(x, row) vizSpectrumSmooth(frequencies, x, row)
#define paletteColour(x) vizPaletteColour(palette, u.crossfade, x)
#define loudnessAt(x) vizLoudnessAt(loudness, u.crossfade, x)

#endif
