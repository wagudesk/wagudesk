#!/usr/bin/env bash
# mcp-site auth test for a local customer stack: tests/run-mcp-auth.sh <customer>
# Adds a throwaway "test" user (random bearer, SHA-256 only on disk) to the
# stack's mcp/users.json for the run, then restores the file.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
c=$1
f="$here/.data/customers/$c/mcp/users.json"
cp "$f" "$f.bak"
trap 'mv "$f.bak" "$f"' EXIT
B="wmcp_$(head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n')"
sha=$(printf '%s' "$B" | sha256sum | cut -d' ' -f1)
jq --arg s "$sha" '. + [{"sha256": $s, "login": "test", "email": "test@example.test", "role": "admin"}]' "$f.bak" >"$f"
export B
docker run --rm -e B --network "wagudesk-${c}_default" \
  -v "$here/tests/step3-mcp-auth.sh:/test.sh:ro" alpine:3.20 sh /test.sh
