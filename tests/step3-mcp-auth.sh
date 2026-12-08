#!/bin/sh
# Step 3: mcp-site bearer auth over the real MCP protocol (Streamable HTTP).
# Runs in a throwaway container on the stack network (tests/run-mcp-auth.sh):
#   $B = a bearer whose SHA-256 is in the stack's mcp/users.json (login "test").
set -eu
apk add --no-cache curl jq >/dev/null
M="${M:-http://mcp-site:8000}"
pass=0 fail=0
ok() { pass=$((pass+1)); echo "  ok   $*"; }
ko() { fail=$((fail+1)); echo "  FAIL $*"; }
H='-H Content-Type:application/json -H Accept:application/json,text/event-stream'
init='{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"wgd-test","version":"0"}}}'

code=$(curl -s -o /dev/null -w '%{http_code}' "$M/health"); [ "$code" = 200 ] && ok "health without auth: 200" || ko "health: $code"
# shellcheck disable=SC2086
code=$(curl -s -o /dev/null -w '%{http_code}' $H -d "$init" "$M/mcp"); [ "$code" = 401 ] && ok "no bearer: 401" || ko "no bearer: $code"
# shellcheck disable=SC2086
code=$(curl -s -o /dev/null -w '%{http_code}' $H -H "Authorization: Bearer wmcp_wrong" -d "$init" "$M/mcp"); [ "$code" = 401 ] && ok "unknown bearer: 401" || ko "unknown bearer: $code"

# shellcheck disable=SC2086
curl -s -D /tmp/h -o /tmp/b $H -H "Authorization: Bearer $B" -d "$init" "$M/mcp"
grep -q '^HTTP/1.1 200' /tmp/h && ok "initialize with bearer: 200" || ko "initialize: $(head -1 /tmp/h)"
sid=$(grep -i '^mcp-session-id:' /tmp/h | cut -d' ' -f2 | tr -d '\r')
S=""; [ -n "$sid" ] && S="-H mcp-session-id:$sid"
# shellcheck disable=SC2086
curl -s -o /dev/null $H $S -H "Authorization: Bearer $B" -d '{"jsonrpc":"2.0","method":"notifications/initialized"}' "$M/mcp"
# shellcheck disable=SC2086
curl -s $H $S -H "Authorization: Bearer $B" \
  -d '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"whoami","arguments":{}}}' "$M/mcp" >/tmp/w
grep -q 'caller: test <test@example.test> role=admin' /tmp/w && ok "whoami sees the caller (test, admin)" || ko "whoami: $(head -c 300 /tmp/w)"
grep -q 'redacted' /tmp/w && ok "authorization header redacted in whoami" || ko "authorization not redacted"

echo "passed=$pass failed=$fail"
[ "$fail" = 0 ]
