# wgd-auth: the sign-in of every customer's chat (OpenID Connect).
FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock* ./
COPY src ./src
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target \
    cargo build --release && cp target/release/wgd-auth /wgd-auth

FROM alpine:3.20
RUN apk add --no-cache tini ca-certificates && adduser -D -u 1000 wgdauth
COPY --from=build /wgd-auth /usr/local/bin/wgd-auth
USER wgdauth
EXPOSE 8000
ENTRYPOINT ["/sbin/tini", "--", "/usr/local/bin/wgd-auth"]
