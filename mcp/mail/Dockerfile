# mcp-mail: the customer's mailboxes (IMAP, SMTP) as MCP tools.
FROM rust:1-alpine AS build
# release, or dev (`wgd … --debug`: faster to build, slower to run).
ARG PROFILE=release
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock* ./
COPY src ./src
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target \
    CARGO_PROFILE_DEV_DEBUG=0 cargo build --profile "$PROFILE" && cp "target/$([ "$PROFILE" = dev ] && echo debug || echo "$PROFILE")/mcp-mail" /mcp-mail

FROM alpine:3.20
RUN apk add --no-cache tini ca-certificates && adduser -D -u 1000 mailmcp
COPY --from=build /mcp-mail /usr/local/bin/mcp-mail
USER mailmcp
EXPOSE 8000
ENTRYPOINT ["/sbin/tini", "--", "/usr/local/bin/mcp-mail"]
