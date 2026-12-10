# mcp-dns: the customer's DNS zones (Infomaniak API) as MCP tools.
FROM rust:1-alpine AS build
# release, or dev (`wgd … --debug`: faster to build, slower to run).
ARG PROFILE=release
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock* ./
COPY src ./src
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target \
    CARGO_PROFILE_DEV_DEBUG=0 cargo build --profile "$PROFILE" && cp "target/$([ "$PROFILE" = dev ] && echo debug || echo "$PROFILE")/mcp-dns" /mcp-dns

FROM alpine:3.20
RUN apk add --no-cache tini ca-certificates && adduser -D -u 1000 dnsmcp
COPY --from=build /mcp-dns /usr/local/bin/mcp-dns
USER dnsmcp
EXPOSE 8000
ENTRYPOINT ["/sbin/tini", "--", "/usr/local/bin/mcp-dns"]
