# mcp-dns: the customer's DNS zones (Infomaniak API) as MCP tools.
FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock* ./
COPY src ./src
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target \
    cargo build --release && cp target/release/mcp-dns /mcp-dns

FROM alpine:3.20
RUN apk add --no-cache tini ca-certificates && adduser -D -u 1000 dnsmcp
COPY --from=build /mcp-dns /usr/local/bin/mcp-dns
USER dnsmcp
EXPOSE 8000
ENTRYPOINT ["/sbin/tini", "--", "/usr/local/bin/mcp-dns"]
