# wgd for the server (wgd-cp: `wgd server install binary`, cp/src/server.rs):
# a static musl binary, taken out of the image (`docker build --output`).
FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target \
    cargo build --release && cp target/release/wgd /wgd

FROM scratch
COPY --from=build /wgd /wgd
