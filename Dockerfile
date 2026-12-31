FROM rust:1.95-bookworm AS rust-base
WORKDIR /src
RUN apt-get update && apt-get install -y --no-install-recommends cmake clang && rm -rf /var/lib/apt/lists/*
COPY Cargo.toml Cargo.lock ./
COPY plugins/ plugins/
COPY crates/ crates/
FROM rust-base AS engine
RUN rustup target add wasm32-unknown-unknown
COPY src/main.rs src/main.rs
RUN cargo rustc --locked -p sideb-recommendations --features bridge --crate-type cdylib --target wasm32-unknown-unknown --release

FROM node:24-bookworm-slim AS web
WORKDIR /web
RUN npm install -g pnpm@12.0.0-rc.8
COPY web/ ./
COPY --from=engine /src/target/wasm32-unknown-unknown/release/sideb_recommendations.wasm /web/src/engine.generated.wasm
RUN pnpm install --frozen-lockfile && pnpm run bundle

FROM rust-base AS server
COPY src/ src/
COPY research/codec_lab.html research/
RUN cargo build --locked --release

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ffmpeg libjxl-tools python3 python3-numpy libchromaprint-tools ca-certificates && rm -rf /var/lib/apt/lists/* && mkdir /music /data /downloads && chown 10001:10001 /data /downloads
WORKDIR /app
COPY research/build_lab.py research/compare_audio.py research/
COPY --from=server /src/target/release/sideb /usr/local/bin/
COPY --from=web /web/dist web/dist
ENV SIDEB_BIND=0.0.0.0:3080 SIDEB_MUSIC=/music SIDEB_DOWNLOADS=/downloads SIDEB_DATA=/data
USER 10001:10001
EXPOSE 3080
CMD ["sideb"]
