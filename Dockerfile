# CAT-Rust Linux build container.
# Produces engine binaries + Tauri app in /out on the host:
#
#   docker build -t cat-rust-builder .
#   docker run --rm -v /path/to/cat-rust:/src -v "$PWD/out":/out cat-rust-builder
FROM ubuntu:24.04

ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
        build-essential pkg-config curl git file \
        libwebkit2gtk-4.1-dev libgtk-3-dev \
        libayatana-appindicator3-dev librsvg2-dev \
        libudev-dev libxdo-dev \
    && rm -rf /var/lib/apt/lists/*

RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
ENV PATH="/root/.cargo/bin:${PATH}"

COPY . /src
WORKDIR /src/engine
RUN cargo build --release && cargo test --release

WORKDIR /src/app/src-tauri
RUN cargo build --release

# collect artifacts
RUN mkdir -p /out && \
    cp /src/engine/target/release/cattool /out/ && \
    cp /src/app/src-tauri/target/release/cat-app /out/ && \
    cp /src/docs/manual.html /out/ 2>/dev/null || true
