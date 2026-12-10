# mcp-git: the customer's code repositories (bare clones mirrored on GitHub),
# their branch rules, git over HTTP for the code workspace.
FROM rust:1-alpine AS build
# release, or dev (`wgd … --debug`: faster to build, slower to run).
ARG PROFILE=release
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock* ./
COPY src ./src
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target \
    CARGO_PROFILE_DEV_DEBUG=0 cargo build --profile "$PROFILE" && cp "target/$([ "$PROFILE" = dev ] && echo debug || echo "$PROFILE")/mcp-git" /mcp-git

FROM alpine:3.20
RUN apk add --no-cache tini ca-certificates git openssh-client \
 && adduser -D -u 1000 git && mkdir -p /repos && chown git /repos
COPY --from=build /mcp-git /usr/local/bin/mcp-git
# GitHub's host key, pinned (the deploy keys push there).
RUN mkdir -p /etc/mcp-git/hooks \
 && echo 'github.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl' > /etc/mcp-git/known_hosts \
 && printf '#!/bin/sh\nexec /usr/local/bin/mcp-git hook pre-receive\n' > /etc/mcp-git/hooks/pre-receive \
 && printf '#!/bin/sh\nexec /usr/local/bin/mcp-git hook post-receive\n' > /etc/mcp-git/hooks/post-receive \
 && chmod 755 /etc/mcp-git/hooks/* \
 && git config --system safe.directory '*' \
 && git config --system uploadpack.allowAnySHA1InWant false
# Same uid as the deploy key and the bind-mounted folders (wgd's user).
USER git
ENV REPOS_DIR=/repos
VOLUME /repos
EXPOSE 8000
ENTRYPOINT ["/sbin/tini", "--", "/usr/local/bin/mcp-git"]
