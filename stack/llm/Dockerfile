# wgd-llm: the teams' OpenRouter keys (extra credit, model), one per server.
FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock* ./
COPY src ./src
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target \
    cargo build --release && cp target/release/wgd-llm /wgd-llm

FROM alpine:3.20
RUN apk add --no-cache tini ca-certificates && adduser -D -u 1000 wgdllm \
    && mkdir -p /var/lib/wgd-llm && chown wgdllm /var/lib/wgd-llm
COPY --from=build /wgd-llm /usr/local/bin/wgd-llm
USER wgdllm
EXPOSE 8000
ENTRYPOINT ["/sbin/tini", "--", "/usr/local/bin/wgd-llm"]
