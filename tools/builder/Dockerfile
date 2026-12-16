FROM rust:1.90-slim-bookworm@sha256:64232e656c058f4468e8d024e990acff04f0fd5a5c0a88a574dc37773d7325c9
RUN rustup component add rustfmt clippy \
 && rustup target add wasm32-unknown-unknown \
 && apt-get update \
 && apt-get install -y --no-install-recommends pkg-config libssl-dev ca-certificates curl postgresql-client python3 \
 && rm -rf /var/lib/apt/lists/*
ENV CARGO_TERM_COLOR=never
WORKDIR /work
