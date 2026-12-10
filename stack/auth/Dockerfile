# wgd-auth: the sign-in of every customer's chat. Build context: stack/
# (the pages embed stack/brand: logo, fonts).
FROM rust:1-alpine AS build
# release, or dev (`wgd … --debug`: faster to build, slower to run).
ARG PROFILE=release
RUN apk add --no-cache musl-dev
WORKDIR /src/auth
COPY auth/Cargo.toml auth/Cargo.lock* ./
COPY auth/src ./src
COPY brand /src/brand
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/auth/target \
    CARGO_PROFILE_DEV_DEBUG=0 cargo build --profile "$PROFILE" && cp "target/$([ "$PROFILE" = dev ] && echo debug || echo "$PROFILE")/wgd-auth" /wgd-auth

FROM alpine:3.20
RUN apk add --no-cache tini ca-certificates && adduser -D -u 1000 wgdauth
COPY --from=build /wgd-auth /usr/local/bin/wgd-auth
USER wgdauth
EXPOSE 8000
ENTRYPOINT ["/sbin/tini", "--", "/usr/local/bin/wgd-auth"]
