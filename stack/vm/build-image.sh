#!/bin/sh
# Build alpine-dev.erofs: unkernel's official Alpine image + dev packages.
# Usage: build-image.sh <alpine.erofs> <out dir> [packages...]
# Runs the work as root in a throwaway x86 Alpine container: apk installs the
# aarch64 packages into the extracted root without running anything aarch64
# (--no-scripts), so no emulation is needed. erofs-utils comes from nixpkgs
# (Alpine's has no zstd decompressor), through a read-only /nix/store mount.
set -eu
in=$(realpath "$1"); out=$(realpath "$2"); shift 2
pkgs=${*:-"bash git openssh-client-default ripgrep hugo less nano"}
erofs=$(nix build --no-link --print-out-paths github:NixOS/nixpkgs/nixos-unstable#erofs-utils.bin 2>/dev/null \
  || nix build --no-link --print-out-paths github:NixOS/nixpkgs/nixos-unstable#erofs-utils | grep -v -- -man)
mkdir -p "$out"
docker run --rm -i \
  -v /nix/store:/nix/store:ro -v "$in":/in/alpine.erofs:ro -v "$out":/out \
  -e PKGS="$pkgs" -e E="$erofs/bin" alpine:edge sh -eu <<'EOF'
r=/rootfs; mkdir -p $r
$E/fsck.erofs --extract=$r --preserve /in/alpine.erofs
grep -q /community $r/etc/apk/repositories || sed -n "s|/main$|/community|p" $r/etc/apk/repositories >> $r/etc/apk/repositories
echo "== repositories"; cat $r/etc/apk/repositories
apk --root $r --arch aarch64 --no-scripts --no-cache --keys-dir $r/etc/apk/keys \
    --repositories-file $r/etc/apk/repositories add $PKGS
# --no-scripts skipped the post-install scripts: list them for review.
echo "== skipped scripts"; tar -tf $r/lib/apk/db/scripts.tar 2>/dev/null | grep -v -E "^(alpine-baselayout|busybox|alpine-conf)" || true
echo "== packages: $(apk --root $r --arch aarch64 info 2>/dev/null | wc -l)"; du -sh $r
rm -f /out/alpine-dev.erofs
$E/mkfs.erofs -L kwroot -zzstd -Efragments,dedupe -T0 /out/alpine-dev.erofs $r
chown "$(stat -c %u:%g /out)" /out/alpine-dev.erofs
ls -la /out
EOF
