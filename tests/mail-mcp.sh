#!/usr/bin/env bash
# mcp-mail end to end: a throwaway GreenMail (IMAP 3143, SMTP 3025, plain),
# mcp-mail built here with three mailboxes (contact: shared; esteban: his,
# may send only to @example.com), then tests/mail-mcp.mjs.
# Needs docker, nix (cargo, node).
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
port=18765
cleanup() {
  [ -n "${pid:-}" ] && kill "$pid" 2>/dev/null || true
  docker rm -f wgd-mail-test >/dev/null 2>&1 || true
  rm -rf "$tmp"
}
trap cleanup EXIT

docker rm -f wgd-mail-test >/dev/null 2>&1 || true
docker run -d --name wgd-mail-test -p 127.0.0.1:13025:3025 -p 127.0.0.1:13143:3143 \
  -e GREENMAIL_OPTS='-Dgreenmail.setup.test.smtp -Dgreenmail.setup.test.imap -Dgreenmail.hostname=0.0.0.0 -Dgreenmail.users=contact:pw-contact@example.com,esteban:pw-esteban@example.com,boss:pw-boss@example.com -Dgreenmail.users.login=email' \
  greenmail/standalone:2.1.2 >/dev/null

(cd "$root/mcp/mail" && nix develop "$root" -c cargo build --release -q)

sha() { printf %s "$1" | sha256sum | cut -d' ' -f1; }
b_est=$(head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \n')
b_boss=$(head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \n')
cat > "$tmp/users.json" <<EOF
[{"sha256":"$(sha "$b_est")","login":"esteban","email":"esteban@example.com","role":"admin"},
 {"sha256":"$(sha "$b_boss")","login":"boss","email":"boss@example.com","role":"member"}]
EOF
srv='"imap":{"host":"127.0.0.1","port":13143,"security":"none"},"smtp":{"host":"127.0.0.1","port":13025,"security":"none"}'
accounts="[{\"id\":\"contact\",\"email\":\"contact@example.com\",$srv,\"password\":\"pw-contact\"},
 {\"id\":\"esteban\",\"email\":\"esteban@example.com\",\"owner\":\"esteban\",$srv,\"password\":\"pw-esteban\",\"send_to\":[\"@example.com\"]}]"

for _ in $(seq 30); do nc -z 127.0.0.1 13143 2>/dev/null && break; sleep 1; done
sleep 2
LISTEN=127.0.0.1:$port MCP_USERS_FILE="$tmp/users.json" MAIL_ACCOUNTS=$(printf %s "$accounts" | base64 -w0) RUST_LOG=warn \
  "$root/mcp/mail/target/release/mcp-mail" &
pid=$!
for _ in $(seq 20); do curl -sf "http://127.0.0.1:$port/health" >/dev/null && break; sleep 0.3; done

MCP_URL="http://127.0.0.1:$port/mcp" BEARER_ESTEBAN=$b_est BEARER_BOSS=$b_boss SMTP_PORT=13025 \
  nix shell nixpkgs#nodejs -c node "$root/tests/mail-mcp.mjs"
