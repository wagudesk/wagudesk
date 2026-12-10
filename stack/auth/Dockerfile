# wgd-auth: the sign-in of every customer's chat. Build context: stack/auth;
# ui/ as the extra context `uisrc` (compose additional_contexts): the pages
# (ui/auth, SvelteKit) are built here and served by wgd-auth (web.rs).
FROM oven/bun:1-alpine AS ui
WORKDIR /ui
COPY --from=uisrc package.json bun.lock ./
RUN bun install --frozen-lockfile
COPY --from=uisrc . .
RUN bun run build:auth

FROM rust:1-alpine AS build
# release, or dev (`wgd … --debug`: faster to build, slower to run).
ARG PROFILE=release
RUN apk add --no-cache musl-dev
WORKDIR /src/auth
COPY Cargo.toml Cargo.lock* ./
COPY src ./src
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/auth/target \
    CARGO_PROFILE_DEV_DEBUG=0 cargo build --profile "$PROFILE" && cp "target/$([ "$PROFILE" = dev ] && echo debug || echo "$PROFILE")/wgd-auth" /wgd-auth

FROM alpine:3.20
RUN apk add --no-cache tini ca-certificates && adduser -D -u 1000 wgdauth
COPY --from=build /wgd-auth /usr/local/bin/wgd-auth
COPY --from=ui /ui/auth/build /usr/share/wgd-auth/ui
USER wgdauth
EXPOSE 8000
ENTRYPOINT ["/sbin/tini", "--", "/usr/local/bin/wgd-auth"]
