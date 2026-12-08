# mcp-site: built static (musl), run with git and Hugo (>= 0.146 layouts).
FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock* ./
COPY src ./src
RUN cargo build --release

FROM alpine:3.20
ARG HUGO_VERSION=0.170.0
ADD --checksum=sha256:0930754ec22ad2dd1a252f8c31a5e57faccc9d15f1c3d381ddafcb96eeb8aef0 \
    https://github.com/gohugoio/hugo/releases/download/v${HUGO_VERSION}/hugo_${HUGO_VERSION}_linux-amd64.tar.gz /tmp/hugo.tgz
RUN apk add --no-cache git ca-certificates tini \
 && tar -xzf /tmp/hugo.tgz -C /usr/local/bin hugo && rm /tmp/hugo.tgz \
 && adduser -D -u 1000 site
COPY --from=build /src/target/release/mcp-site /usr/local/bin/mcp-site
USER site
EXPOSE 8000
ENTRYPOINT ["/sbin/tini", "--", "/usr/local/bin/mcp-site"]
