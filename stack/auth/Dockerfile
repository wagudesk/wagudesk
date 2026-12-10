# wgd-auth: the sign-in of every customer's chat. Build context: stack/
# (the pages embed stack/gateway/brand: logo, fonts).
FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /src/auth
COPY auth/Cargo.toml auth/Cargo.lock* ./
COPY auth/src ./src
COPY gateway/brand /src/gateway/brand
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/auth/target \
    cargo build --release && cp target/release/wgd-auth /wgd-auth

FROM alpine:3.20
RUN apk add --no-cache tini ca-certificates && adduser -D -u 1000 wgdauth
COPY --from=build /wgd-auth /usr/local/bin/wgd-auth
USER wgdauth
EXPOSE 8000
ENTRYPOINT ["/sbin/tini", "--", "/usr/local/bin/wgd-auth"]
