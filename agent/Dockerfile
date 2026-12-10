# wgd-agent: the team's agent server, its chat page (ui/, built here and
# served by the server) and the code workspace's files (vm-web/, the VM
# image, unkernel, xterm: src/vm). Build context: agent/; ui/ as the extra
# context `uisrc`, stack/skills/ (wagudesk's common skills) as `skills`
# (compose additional_contexts). UI_BASE: the page's prefix
# under its host ("": at the root). Everything is built
# here (no Nix needed on the server); downloads pinned by sha256.
FROM oven/bun:1-alpine AS ui
WORKDIR /ui
COPY --from=uisrc package.json bun.lock ./
RUN bun install --frozen-lockfile
COPY --from=uisrc . .
ARG UI_BASE=""
RUN UI_BASE="$UI_BASE" bun run build

FROM rust:1-alpine AS build
# release, or dev (`wgd … --debug`: faster to build, slower to run).
ARG PROFILE=release
# aws-lc-sys (rustls' crypto): cmake and a C compiler; sqlite, zstd: cc.
RUN apk add --no-cache musl-dev cmake make perl g++ linux-headers
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target \
    CARGO_PROFILE_DEV_DEBUG=0 cargo build --profile "$PROFILE" && cp "target/$([ "$PROFILE" = dev ] && echo debug || echo "$PROFILE")/wgd-agent" /wgd-agent

# erofs-utils with zstd (Alpine's has no zstd decompressor; 1.9.4: older
# ones cannot read the "packed" file of unkernel's images).
FROM alpine:3.24 AS erofs
ADD --checksum=sha256:7d135aa2550326a5acf20f53c518aea5a8900015ce50700044e40f818c31dd80 \
    https://git.kernel.org/pub/scm/linux/kernel/git/xiang/erofs-utils.git/snapshot/erofs-utils-1.9.4.tar.gz /tmp/erofs.tgz
RUN apk add --no-cache build-base autoconf automake libtool pkgconf zstd-dev lz4-dev util-linux-dev zlib-dev \
 && tar -xzf /tmp/erofs.tgz -C /tmp && cd /tmp/erofs-utils-1.9.4 \
 && ./autogen.sh >/dev/null && ./configure -q --with-libzstd --disable-fuse \
 && make -s -j"$(nproc)" && make -s install

# The VM's disk: unkernel's official Alpine image plus development tools.
# apk installs the aarch64 packages into the unpacked root from here (x86)
# without running anything aarch64 (--no-scripts): no emulation.
FROM erofs AS image
ADD --checksum=sha256:b7f5c84d35dbcb999a8b59e57928fc3411e5f153d7cbf8422dd8efee60da15af \
    https://github.com/pithings/unkernel/releases/download/v0.3.0-261130-3ef745b/alpine.erofs /tmp/alpine.erofs
ARG PACKAGES="bash git openssh-client-default ripgrep hugo less nano"
RUN r=/rootfs && mkdir -p $r \
 && fsck.erofs --extract=$r --preserve /tmp/alpine.erofs \
 && (grep -q /community $r/etc/apk/repositories || sed -n 's|/main$|/community|p' $r/etc/apk/repositories >> $r/etc/apk/repositories) \
 && apk --root $r --arch aarch64 --no-scripts --no-cache --keys-dir $r/etc/apk/keys \
        --repositories-file $r/etc/apk/repositories add $PACKAGES \
 && mkfs.erofs -L kwroot -zzstd -Efragments,dedupe -T0 /alpine-dev.erofs $r >/dev/null

# The frame's libraries: unkernel (Linux in WebAssembly, the browser host) and xterm.
FROM alpine:3.20 AS assets
ADD --checksum=sha256:5c1c7de2663a6ef5a66ac527c8e5eb6cbc2b815f0f5d8d08a0f6275dab77ee90 \
    https://registry.npmjs.org/unkernel/-/unkernel-0.3.0-261130-3ef745b.tgz /tmp/unkernel.tgz
ADD --checksum=sha256:e164b2d2da739ca1b2d16bb62c09e41be967008acecefc071d3d06a211c20184 \
    https://registry.npmjs.org/@xterm/xterm/-/xterm-6.1.0-beta.340.tgz /tmp/xterm.tgz
RUN mkdir -p /srv/vm/unkernel /srv/vm/xterm /tmp/u /tmp/x \
 && tar -xzf /tmp/unkernel.tgz -C /tmp/u && cp -r /tmp/u/package/dist/. /srv/vm/unkernel/ \
 && tar -xzf /tmp/xterm.tgz -C /tmp/x && cp /tmp/x/package/lib/xterm.mjs /tmp/x/package/css/xterm.css /srv/vm/xterm/

FROM alpine:3.20
# Chat images for mcp-site's image_read go in /attach (AGENT_ATTACH_DIR, the
# stack's `attach` volume): the directory is the agent's here, so the volume
# is too when Docker first fills it.
RUN apk add --no-cache tini ca-certificates && adduser -D -u 1000 agent \
 && mkdir /attach && chown agent:agent /attach
COPY --from=assets /srv/vm /srv/vm
COPY --from=image /alpine-dev.erofs /srv/vm/alpine-dev.erofs
COPY vm-web/ /srv/vm/
COPY --from=build /wgd-agent /usr/local/bin/wgd-agent
COPY --from=ui /ui/build /srv/ui
COPY --from=skills . /srv/skills
ENV AGENT_UI_DIR=/srv/ui AGENT_VM_DIR=/srv/vm AGENT_SKILLS_DIR=/srv/skills AGENT_LISTEN=0.0.0.0:3000
USER agent
EXPOSE 3000
ENTRYPOINT ["/sbin/tini", "--", "/usr/local/bin/wgd-agent"]
