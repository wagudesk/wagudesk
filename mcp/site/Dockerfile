# mcp-site: built static (musl), run with git, ssh (deploy key to GitHub) and
# Hugo (>= 0.146 layouts).
# Hugo version (global: the hugo-* stages below).
ARG HUGO_VERSION=0.170.0
FROM rust:1-alpine AS build
# release, or dev (`wgd … --debug`: faster to build, slower to run).
ARG PROFILE=release
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock* ./
COPY src ./src
# BuildKit caches (registry, target/) survive between builds: a deploy
# recompiles mcp-site only, not every dependency (minutes on the VPS).
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target \
    CARGO_PROFILE_DEV_DEBUG=0 cargo build --profile "$PROFILE" && cp "target/$([ "$PROFILE" = dev ] && echo debug || echo "$PROFILE")/mcp-site" /mcp-site

# Hugo for the target platform (wgd builds for the server's, [deploy]
# platform): one stage per architecture, each pinned by sha256; only
# hugo-$TARGETARCH is built.
FROM alpine:3.20 AS hugo-amd64
ARG HUGO_VERSION
ADD --checksum=sha256:0930754ec22ad2dd1a252f8c31a5e57faccc9d15f1c3d381ddafcb96eeb8aef0 \
    https://github.com/gohugoio/hugo/releases/download/v${HUGO_VERSION}/hugo_${HUGO_VERSION}_linux-amd64.tar.gz /tmp/hugo.tgz
FROM alpine:3.20 AS hugo-arm64
ARG HUGO_VERSION
ADD --checksum=sha256:4ec3acd12ac17dbffb34fa453d3630dc0926a2314c8cd4964a550cfa9a4dbc73 \
    https://github.com/gohugoio/hugo/releases/download/v${HUGO_VERSION}/hugo_${HUGO_VERSION}_linux-arm64.tar.gz /tmp/hugo.tgz
FROM hugo-${TARGETARCH} AS hugo
RUN tar -xzf /tmp/hugo.tgz -C /usr/local/bin hugo

FROM alpine:3.20
COPY --from=hugo /usr/local/bin/hugo /usr/local/bin/hugo
RUN apk add --no-cache git openssh-client ca-certificates tini \
 && adduser -D -u 1000 site \
 && mkdir -p /etc/mcp-site \
 # GitHub's published host key (api.github.com/meta), pinned: no TOFU.
 && echo 'github.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl' >/etc/mcp-site/known_hosts
COPY --from=build /mcp-site /usr/local/bin/mcp-site
# Hugo settings applied over every site build (security lock, see the file).
COPY hugo-lock.toml /etc/mcp-site/hugo-lock.toml
USER site
# Worktrees and the workspace are the same user's (uid 1000): no
# "dubious ownership" refusal from git.
EXPOSE 8000
ENTRYPOINT ["/sbin/tini", "--", "/usr/local/bin/mcp-site"]
