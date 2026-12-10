# wgd-agent: the team's agent server, and its chat page (ui/, built here and
# served by the server). Build context: agent/; ui/ as the extra context
# `uisrc` (compose additional_contexts). UI_BASE: the page's prefix ("/v2"
# next to IronClaw, "" once it replaces it).
FROM oven/bun:1-alpine AS ui
WORKDIR /ui
COPY --from=uisrc package.json bun.lock ./
RUN bun install --frozen-lockfile
COPY --from=uisrc . .
ARG UI_BASE=/v2
RUN UI_BASE="$UI_BASE" bun run build

FROM rust:1-alpine AS build
# aws-lc-sys (rustls' crypto): cmake and a C compiler; sqlite, zstd: cc.
RUN apk add --no-cache musl-dev cmake make perl g++ linux-headers
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target \
    cargo build --release && cp target/release/wgd-agent /wgd-agent

FROM alpine:3.20
# uid 1000, as IronClaw: it writes chat images in its workspace volume
# (AGENT_ATTACH_DIR) for mcp-site's image_read.
RUN apk add --no-cache tini ca-certificates && adduser -D -u 1000 agent
COPY --from=build /wgd-agent /usr/local/bin/wgd-agent
COPY --from=ui /ui/build /srv/ui
ENV AGENT_UI_DIR=/srv/ui AGENT_LISTEN=0.0.0.0:3000
USER agent
EXPOSE 3000
ENTRYPOINT ["/sbin/tini", "--", "/usr/local/bin/wgd-agent"]
