#!/usr/bin/env python3
"""Renders the desktop visualiser programs to images, at fixed made-up inputs, as the app
draws them (rust/apps/music-linux/src/visualizer_pane.rs): `#version 150`, the preamble and
the program in one fragment shader, one full-screen triangle, the four textures in the
app's formats and filters, the same uniforms. Headless, through EGL.

    frames.py render SHADERS OUT              each program's frames as PNG
    frames.py compare REFERENCE SHADERS       every frame of every program, pixel by pixel

SHADERS is a folder with vertex.glsl, the viz_*.glsl programs and what goes before each
(prelude.glsl, or library.glsl and legacy.glsl, as the app joins them), or
`git:REV` for that folder as it is at REV. `compare` prints, per program, how many pixels
of its frames differ and by how much, and fails when any does.
"""
import math
import subprocess
import sys
from pathlib import Path

import moderngl
import numpy as np
from PIL import Image

SHADER_PATH = "rust/apps/music-linux/resources/shaders"
PALETTE_SIZE, BANDS, HISTORY_ROWS, LOUDNESS_TEXELS = 32, 64, 32, 128

# Width, height, seconds, progress, crossfade, pixel ratio.
CASES = [
    (640, 360, 0.0, 0.0, 0.0, 1.0),
    (640, 360, 2.5, 0.37, 0.0, 1.0),
    (640, 360, 17.25, 0.52, 0.6, 2.0),
    (360, 640, 123.4, 0.91, 0.25, 2.0),
    (512, 512, 1000.75, 0.13, 1.0, 1.5),
]


def read_shaders(source):
    """What goes before each program (the old preamble, or the library and what is left of
    the old names), the vertex shader, and each program's text, by program name."""
    if source.startswith("git:"):
        rev = source[4:]
        root = subprocess.run(["git", "rev-parse", "--show-toplevel"], capture_output=True, text=True, check=True).stdout.strip()
        names = subprocess.run(["git", "-C", root, "ls-tree", "--name-only", f"{rev}:{SHADER_PATH}"],
                               capture_output=True, text=True, check=True).stdout.split()
        def text(name):
            return subprocess.run(["git", "-C", root, "show", f"{rev}:{SHADER_PATH}/{name}"],
                                  capture_output=True, text=True, check=True).stdout
    else:
        folder = Path(source)
        names = [p.name for p in folder.iterdir()]
        def text(name):
            return (folder / name).read_text()
    programs = {n[:-5]: text(n) for n in sorted(names) if n.startswith("viz_") and n.endswith(".glsl")}
    if "prelude.glsl" in names:
        before = text("prelude.glsl")
    else:
        before = "\n".join(text(n) for n in ("library.glsl", "legacy.glsl") if n in names)
    return before, text("vertex.glsl"), programs


def inputs(time, crossfade):
    """Made-up textures that move with time: two palettes, a spectrum with its peaks, the
    loudness, and a history of spectra."""
    t = time
    palette = np.zeros((2, PALETTE_SIZE, 4), np.uint8)
    for row in range(2):
        for i in range(PALETTE_SIZE):
            x = i / (PALETTE_SIZE - 1)
            palette[row, i] = [
                int(255 * (0.5 + 0.5 * math.sin(6.28 * x + row * 1.3))),
                int(255 * (0.5 + 0.5 * math.sin(6.28 * x + 2.1 + row))),
                int(255 * (0.5 + 0.5 * math.sin(6.28 * x + 4.2 - row))),
                255,
            ]
    band = np.arange(BANDS, dtype=np.float32)
    amplitude = 0.5 + 0.45 * np.sin(band * 0.37 + t * 1.9) * np.exp(-band / 70.0)
    peaks = np.minimum(1.0, amplitude + 0.08 + 0.05 * np.cos(band * 0.21 + t))
    frequencies = np.stack([amplitude, peaks]).astype(np.float32)
    texel = np.arange(LOUDNESS_TEXELS, dtype=np.float32)
    loudness = np.stack([
        0.5 + 0.4 * np.sin(texel * 0.11 + t * 0.7),
        0.5 + 0.4 * np.sin(texel * 0.13 + t * 0.5 + 1.0),
    ]).astype(np.float32)
    rows = np.arange(HISTORY_ROWS, dtype=np.float32)[:, None]
    history = (0.5 + 0.45 * np.sin(band[None, :] * 0.37 + (t - rows * 0.05) * 1.9)).astype(np.float32)
    return palette, frequencies, loudness, history


def render(ctx, prelude, vertex, program_text, case):
    width, height, time, progress, crossfade, ratio = case
    program = ctx.program(
        vertex_shader="#version 150\n" + vertex,
        fragment_shader="#version 150\n" + prelude + "\n" + program_text,
    )
    palette, frequencies, loudness, history = inputs(time, crossfade)
    textures = [
        ctx.texture((PALETTE_SIZE, 2), 4, palette.tobytes(), dtype="f1"),
        ctx.texture((BANDS, 2), 1, frequencies.astype(np.float16).tobytes(), dtype="f2"),
        ctx.texture((LOUDNESS_TEXELS, 2), 1, loudness.astype(np.float16).tobytes(), dtype="f2"),
        ctx.texture((BANDS, HISTORY_ROWS), 1, history.astype(np.float16).tobytes(), dtype="f2"),
    ]
    filters = [moderngl.LINEAR, moderngl.LINEAR, moderngl.NEAREST, moderngl.LINEAR]
    for unit, (name, texture, f) in enumerate(zip(["palette", "frequencies", "loudness", "history"], textures, filters)):
        texture.filter = (f, f)
        texture.repeat_x = texture.repeat_y = False
        texture.use(unit)
        if name in program:
            program[name] = unit
    values = {"u.resolution": (float(width), float(height)), "u.time": time, "u.progress": progress,
              "u.crossfade": crossfade, "u.pixelRatio": ratio, "u.frequencyHistoryIndex": 7.0}
    for name, value in values.items():
        if name in program:
            program[name] = value
    target = ctx.simple_framebuffer((width, height), components=4)
    target.use()
    ctx.clear(0.0, 0.0, 0.0, 0.0)
    ctx.vertex_array(program, []).render(moderngl.TRIANGLES, vertices=3)
    pixels = np.frombuffer(target.read(components=4), np.uint8).reshape(height, width, 4)
    for texture in textures:
        texture.release()
    target.release()
    program.release()
    return pixels


def frames(source):
    ctx = moderngl.create_standalone_context(backend="egl", require=330, libgl="libGL.so.1", libegl="libEGL.so.1")
    prelude, vertex, programs = read_shaders(source)
    return {name: [render(ctx, prelude, vertex, text, case) for case in CASES] for name, text in programs.items()}


def main(argv):
    if len(argv) != 3 or argv[0] not in ("render", "compare"):
        sys.exit(__doc__)
    if argv[0] == "render":
        out = Path(argv[2])
        out.mkdir(parents=True, exist_ok=True)
        for name, images in frames(argv[1]).items():
            for i, pixels in enumerate(images):
                Image.fromarray(pixels[::-1]).save(out / f"{name}-{i}.png")
        return
    reference, candidate = frames(argv[1]), frames(argv[2])
    differing = 0
    for name in sorted(set(reference) | set(candidate)):
        if name not in reference or name not in candidate:
            print(f"{name}: only in {'the reference' if name in reference else 'the candidate'}")
            differing += 1
            continue
        pixels = sum(int(np.any(a != b, axis=2).sum()) for a, b in zip(reference[name], candidate[name]))
        largest = max(int(np.abs(a.astype(int) - b.astype(int)).max()) for a, b in zip(reference[name], candidate[name]))
        total = sum(a.shape[0] * a.shape[1] for a in reference[name])
        print(f"{name}: {pixels} of {total} pixels differ" + (f", by up to {largest}/255" if pixels else ""))
        differing += pixels > 0
    sys.exit(1 if differing else 0)


if __name__ == "__main__":
    main(sys.argv[1:])
