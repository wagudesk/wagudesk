#!/usr/bin/env bash
# mcp-site image_read end to end, without a stack: a chat attachment laid
# out as wgd-agent keeps it (ATTACH_ROOT/tenants/wgd/users/<login>/
# attachments/<thread>/<file>, agent/src/api.rs attach), read by its path as
# the assistant sees it (/workspace/attachments/<thread>/<file>) and sent to the real vision model with a
# customer's key (wagudesk.toml [llm]; costs a fraction of a cent).
#   tests/image-read.sh <customer> [mcp-site binary]
# The key goes from gopass to mcp-site through the environment (never
# printed). The image (a random code) is drawn by ImageMagick in a
# throwaway container. Checks: the code is read back, path traversal and a
# missing attachment are refused, HEIC is refused with advice. Needs docker,
# gopass, jq, curl.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
customer=${1:?customer id}
bin=${2:-$here/mcp/site/target/release/mcp-site}
t=$(mktemp -d)
trap 'kill $pid 2>/dev/null || true; rm -rf "$t"' EXIT

code=$((RANDOM % 9000 + 1000))
thread=$(cat /proc/sys/kernel/random/uuid)
dir="$t/ws/tenants/wgd/users/aline/attachments/$thread"
mkdir -p "$dir" "$t/etc"
docker run --rm -v "$dir:/out" alpine:3.20 sh -c \
  "apk add --no-cache imagemagick font-dejavu >/dev/null && magick -size 640x240 xc:white -font DejaVu-Sans-Bold -pointsize 56 -fill black -gravity center -annotate +0+0 'TICKET $code' /out/1-ticket.png && chown $(id -u):$(id -g) /out/1-ticket.png"
printf 'x' >"$dir/2-photo.heic"

A="wmcp_test_$RANDOM$RANDOM"
printf '[{"sha256":"%s","login":"aline","email":"aline@example.test","role":"member"}]' \
  "$(printf '%s' "$A" | sha256sum | cut -d' ' -f1)" >"$t/etc/users.json"
model=$(sed -n '/^\[llm\]/,/^\[/{s/^model = "\(.*\)"/\1/p}' "$here/wagudesk.toml")
base=$(sed -n '/^\[llm\]/,/^\[/{s/^base_url = "\(.*\)"/\1/p}' "$here/wagudesk.toml")
LLM_API_KEY=$(gopass show -o "wagudesk/$customer/openrouter/key" </dev/null)
export LLM_API_KEY
port=$((20000 + RANDOM % 20000))
mkdir -p "$t/work" "$t/www"
LISTEN=127.0.0.1:$port MCP_USERS_FILE=$t/etc/users.json WORK_DIR=$t/work WWW_DIR=$t/www \
  ATTACH_ROOT=$t/ws LLM_BASE_URL=$base VISION_MODEL=$model RUST_LOG=warn "$bin" &
pid=$!
unset LLM_API_KEY
for _ in $(seq 50); do curl -sf "http://127.0.0.1:$port/health" >/dev/null && break; sleep 0.1; done

U="http://127.0.0.1:$port/mcp"
S=$(curl -s -D - -o /dev/null -H "Authorization: Bearer $A" -H 'Content-Type: application/json' \
  -H 'Accept: application/json, text/event-stream' \
  -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}' "$U" |
  tr -d '\r' | awk -F': ' 'tolower($1)=="mcp-session-id"{print $2}')
curl -s -o /dev/null -H "Authorization: Bearer $A" -H "Mcp-Session-Id: $S" -H 'Content-Type: application/json' \
  -H 'Accept: application/json, text/event-stream' -d '{"jsonrpc":"2.0","method":"notifications/initialized"}' "$U"
n=1
call() { # $1 args json
  n=$((n + 1))
  curl -s -H "Authorization: Bearer $A" -H "Mcp-Session-Id: $S" -H 'Content-Type: application/json' \
    -H 'Accept: application/json, text/event-stream' \
    -d "$(jq -nc --argjson a "$1" --argjson id $n '{jsonrpc:"2.0",id:$id,method:"tools/call",params:{name:"image_read",arguments:$a}}')" "$U" |
    sed -n 's/^data: //p' | jq -c '{isError: (.result.isError // false), text: ([.result.content[]?.text] | join("")), error: .error.message}'
}
fails=0
check() { if echo "$2" | jq -e "$3" >/dev/null; then echo "ok   $1"; else echo "FAIL $1: $2"; fails=$((fails + 1)); fi; }

p="/workspace/attachments/$thread/1-ticket.png"
r=$(call "$(jq -nc --arg p "$p" '{path:$p}')"); check "reads the attachment (code $code)" "$r" "(.isError | not) and (.text | test(\"$code\"))"
echo "     $(echo "$r" | jq -r .text | head -c 160)"
r=$(call "$(jq -nc --arg p "$p" '{path:$p, question:"Quel nombre est écrit ? Réponds seulement le nombre."}')"); check "answers a question" "$r" "(.isError | not) and (.text | test(\"$code\"))"
r=$(call '{"path":"/workspace/attachments/../../../etc/passwd"}'); check "refuses .." "$r" '.isError and (.text | test("invalid"))'
r=$(call "$(jq -nc --arg p "/workspace/attachments/$(cat /proc/sys/kernel/random/uuid)/1-x.png" '{path:$p}')"); check "missing attachment" "$r" '.isError and (.text | test("no attachment"))'
r=$(call "$(jq -nc --arg p "/workspace/attachments/$thread/2-photo.heic" '{path:$p}')"); check "HEIC refused with advice" "$r" '.isError and (.text | test("JPEG"))'
echo "failed=$fails"
[ "$fails" = 0 ]
