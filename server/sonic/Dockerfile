# The analysis worker, the library server and its web player, built from the repository's Rust
# workspace, which compose passes in as the `rust` build context (compose.yaml).
FROM rust:1-bookworm AS analyser
# bindgen needs libclang when building the worker's native DSP dependency.
RUN apt-get update \
    && apt-get install -y --no-install-recommends libclang-dev \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY --from=rust . .
ARG CARGO_BUILD_JOBS=4
RUN cargo build --release --locked -p music-analyse -p music-library \
    && cp target/release/music-analyse target/release/music-library /

# The web player (rust/apps/music-web): WebAssembly and its JavaScript glue, from the same
# wasm-bindgen version the crate pins, beside its page and stylesheet.
FROM rust:1-bookworm AS web
RUN rustup target add wasm32-unknown-unknown \
    && cargo install wasm-bindgen-cli --version 0.2.130 --locked
WORKDIR /src
COPY --from=rust . .
ARG CARGO_BUILD_JOBS=4
RUN cargo build --release --locked -p music-web --target wasm32-unknown-unknown \
    && wasm-bindgen --target web --no-typescript --out-dir /web target/wasm32-unknown-unknown/release/music_web.wasm \
    && cp apps/music-web/static/* /web/

FROM python:3.12-slim AS beats
WORKDIR /src
COPY beat-network .
RUN pip install --no-cache-dir -r requirements.txt \
    && python export.py /beat-this-small.onnx

FROM python:3.12-slim

ENV PYTHONUNBUFFERED=1

# FFmpeg reads what the worker's own decoder cannot (Opus, WMA).
RUN apt-get update \
    && apt-get install -y --no-install-recommends ffmpeg \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY requirements.txt .
RUN pip install --no-cache-dir -r requirements.txt
# The music API's web server and MCP server: pinned, and a layer of their own.
COPY requirements-api.txt .
RUN pip install --no-cache-dir -r requirements-api.txt
COPY --from=analyser /music-analyse /music-library /usr/local/bin/
COPY --from=web /web /usr/local/share/music-web
COPY --from=beats /beat-this-small.onnx /usr/local/share/beat-this-small.onnx
COPY sonic ./sonic

EXPOSE 8650
CMD ["python", "-m", "sonic", "serve"]
