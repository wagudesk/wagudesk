# The team's MCP servers in one image (wagudesk/mcp): mcp-site, mcp-git,
# mcp-compta, mcp-mail, mcp-dns, mcp-llm. One build, one image to ship;
# still one container per server (stack/compose.yml: each its command,
# its secrets, its network address). Built static (musl).
# Hugo version (global: the hugo-* stages below).
ARG HUGO_VERSION=0.170.0
FROM rust:1-alpine AS build
# release, or dev (`wgd … --debug`: faster to build, slower to run).
ARG PROFILE=release
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY . .
# One target directory for the six crates: the dependencies they share
# (tokio, axum, rmcp, reqwest…) compile once. BuildKit caches (registry,
# target/) survive between builds.
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/target \
    set -e; out="$([ "$PROFILE" = dev ] && echo debug || echo "$PROFILE")"; \
    for c in site git compta mail dns llm; do \
      CARGO_TARGET_DIR=/target CARGO_PROFILE_DEV_DEBUG=0 cargo build --profile "$PROFILE" --manifest-path "$c/Cargo.toml"; \
      cp "/target/$out/mcp-$c" "/mcp-$c"; \
    done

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
# One user, uid 1000 (the bind-mounted folders' and the deploy keys'):
# worktrees, workspace and repositories are the same user's, no "dubious
# ownership" refusal from git.
RUN apk add --no-cache tini ca-certificates git openssh-client \
 && adduser -D -u 1000 mcp \
 && mkdir -p /repos /etc/mcp-site /etc/mcp-git/hooks && chown mcp /repos \
 # GitHub's published host key (api.github.com/meta), pinned: no TOFU.
 && echo 'github.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl' > /etc/mcp-site/known_hosts \
 && cp /etc/mcp-site/known_hosts /etc/mcp-git/known_hosts \
 && printf '#!/bin/sh\nexec /usr/local/bin/mcp-git hook pre-receive\n' > /etc/mcp-git/hooks/pre-receive \
 && printf '#!/bin/sh\nexec /usr/local/bin/mcp-git hook post-receive\n' > /etc/mcp-git/hooks/post-receive \
 && chmod 755 /etc/mcp-git/hooks/* \
 && git config --system safe.directory '*' \
 && git config --system uploadpack.allowAnySHA1InWant false
COPY --from=build /mcp-site /mcp-git /mcp-compta /mcp-mail /mcp-dns /mcp-llm /usr/local/bin/
# Hugo settings applied over every site build (security lock, see the file).
COPY site/hugo-lock.toml /etc/mcp-site/hugo-lock.toml
USER mcp
EXPOSE 8000
# The server: the service's command (stack/images.yml).
ENTRYPOINT ["/sbin/tini", "--"]
