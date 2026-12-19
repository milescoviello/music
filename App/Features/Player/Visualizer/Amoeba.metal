#include "VisualizerLibrary.h"

// Amoeba: fourteen soft blobs circling the centre, each pushed out by its own slice of the
// spectrum, melting into one another; where they pile up, the palette shows through by
// distance from the centre. The blobs' potential follows Inigo Quilez's metaballs, under
// this licence:
//
// The MIT License
// Copyright © 2014 Inigo Quilez
// Permission is hereby granted, free of charge, to any person obtaining a copy of this
// software and associated documentation files (the "Software"), to deal in the Software
// without restriction, including without limitation the rights to use, copy, modify,
// merge, publish, distribute, sublicense, and/or sell copies of the Software, and to
// permit persons to whom the Software is furnished to do so, subject to the following
// conditions: The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software. THE SOFTWARE IS PROVIDED "AS IS",
// WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE
// WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN
// NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR
// OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT
// OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

VIZ_FRAGMENT(viz_amoeba) {
    float2 at = (-u.resolution + 2.0 * vizPixel(in, u)) / u.resolution.y;
    float3 sum = float3(0);
    float apart = 3.141592653589793 * 2. / float(14);
    for (int i = 0; i < 14; i++) {
        float angle = apart * float(i) + (u.time * 0.5 + spectrum(0.7));
        float reach = spectrum(float(i) / float(14)) * 4.0 + sin(u.time / 3.0) / 3.0;
        float2 blob = float2(sin(angle) * 0.5, cos(angle) * 0.5) * reach;
        sum += (1.0 - ease(0.2, 0.4, length(at - blob))) * paletteColour(reach / 2.5).rgb;
    }
    float3 colour = mix(sum, paletteColour(length(at)).rgb, ease(0.6, 0.91, sum));
    return toScreen(float4(colour, sqrt(length(colour))));
}
