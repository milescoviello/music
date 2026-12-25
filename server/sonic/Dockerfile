# The music server, its analysis worker, the library server and the web player, built from the
# repository's Rust workspace, which compose passes in as the `rust` build context (compose.yaml).
FROM rust:1-bookworm AS built
# bindgen needs libclang when building the worker's native DSP dependency.
RUN apt-get update \
    && apt-get install -y --no-install-recommends libclang-dev \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY --from=rust . .
ARG CARGO_BUILD_JOBS=4
RUN cargo build --release --locked -p music-server -p music-analyse -p music-library \
    && cp target/release/music-server target/release/music-analyse target/release/music-library /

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

FROM debian:bookworm-slim AS fetched
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl unzip \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /fetched
RUN fetch() { curl -fsSL --retry 3 -o "$2" "$1" && echo "$3  $2" | sha256sum -c -; } \
    && fetch https://files.pythonhosted.org/packages/source/u/unidic-lite/unidic-lite-1.0.8.tar.gz unidic.tar.gz \
        db9d4572d9fdd4d00a97949d4b0741ec480ee05a7e7e2e32f547500dae27b245 \
    && mkdir unidic-lite \
    && tar -xzf unidic.tar.gz --strip-components=3 -C unidic-lite unidic-lite-1.0.8/unidic_lite/dicdir \
    && fetch https://github.com/yt-dlp/yt-dlp/releases/download/2026.12.12/yt-dlp_linux.zip yt-dlp.zip \
        37490532c844b62736f0625b355ef7af7f9006ffc7a7fcb51a4a0edd07294367 \
    && unzip -q yt-dlp.zip -d yt-dlp \
    && chmod +x yt-dlp/yt-dlp_linux \
    && fetch https://github.com/denoland/deno/releases/download/v2.9.10/deno-x86_64-unknown-linux-gnu.zip deno.zip \
        8ce63c0f2940d01c56d01c24669876398f2308ace98791f0648e882e09cb2b63 \
    && unzip -q deno.zip

FROM debian:bookworm-slim

# FFmpeg reads what the worker's own decoder cannot (Opus, WMA).
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates ffmpeg \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /data
COPY --from=fetched /fetched/unidic-lite /usr/local/share/unidic-lite
COPY --from=fetched /fetched/yt-dlp /usr/local/lib/yt-dlp
# yt-dlp runs YouTube's JavaScript challenge in Deno.
COPY --from=fetched /fetched/deno /usr/local/bin/deno
COPY --from=beats /beat-this-small.onnx /usr/local/share/beat-this-small.onnx
COPY --from=web /web /usr/local/share/music-web
COPY --from=built /music-server /music-analyse /music-library /usr/local/bin/

EXPOSE 8650
CMD ["music-server", "serve"]
