# mcp-vm: built static (musl). It runs nothing itself: the VM is in the
# user's browser; this only relays the assistant's calls to it.
FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock* ./
COPY src ./src
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release && cp target/release/mcp-vm /mcp-vm

FROM alpine:3.20
RUN apk add --no-cache tini && adduser -D -u 1000 vm
COPY --from=build /mcp-vm /usr/local/bin/mcp-vm
USER vm
EXPOSE 8000
ENTRYPOINT ["/sbin/tini", "--", "/usr/local/bin/mcp-vm"]
