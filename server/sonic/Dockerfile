# The analysis worker and the library server, built from the repository's Rust workspace,
# which compose passes in as the `rust` build context (compose.yaml).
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
COPY sonic ./sonic

EXPOSE 8650
CMD ["python", "-m", "sonic", "serve"]
