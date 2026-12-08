#!/usr/bin/env bash
# mcp-site site-editor tools, end to end, without a stack:
#   tests/site-tools.sh <workspace clone> [mcp-site binary]
# Runs the binary (cargo build --release in mcp/site) on a throwaway copy of
# the workspace, with a local bare repo as "GitHub" (no deploy key: commits
# stay local, which the tools report), then drives the tools over MCP
# Streamable HTTP as an admin and a member: overview, read, start, edit,
# piece_upsert, preview (Hugo), member publish refused, admin publish (merge,
# live release, current symlink), discard. Needs hugo, git, jq, curl.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
src=$(cd "${1:?workspace clone}" && pwd)
bin=${2:-$here/mcp/site/target/release/mcp-site}
t=$(mktemp -d)
trap 'kill $pid 2>/dev/null || true; rm -rf "$t"' EXIT

git clone -q "$src" "$t/ws"
mkdir -p "$t/work" "$t/www" "$t/etc"
A="wmcp_test_admin_$RANDOM$RANDOM"; M="wmcp_test_member_$RANDOM$RANDOM"
h() { printf '%s' "$1" | sha256sum | cut -d' ' -f1; }
cat >"$t/etc/users.json" <<EOF
[{"sha256":"$(h "$A")","login":"aline","email":"aline@example.test","role":"admin"},
 {"sha256":"$(h "$M")","login":"dana","email":"dana@example.test","role":"member"}]
EOF
port=$((20000 + RANDOM % 20000))
LISTEN=127.0.0.1:$port MCP_USERS_FILE=$t/etc/users.json WORKSPACE=$t/ws WORK_DIR=$t/work WWW_DIR=$t/www \
  GIT_KEY=$t/etc/none SITE_URL=https://site.test/ PREVIEW_URL=https://preview.test/ RUST_LOG=warn \
  "$bin" &
pid=$!
for _ in $(seq 50); do curl -sf "http://127.0.0.1:$port/health" >/dev/null && break; sleep 0.1; done

U="http://127.0.0.1:$port/mcp"
session() { # $1 bearer -> session id
  curl -s -D - -o /dev/null -H "Authorization: Bearer $1" -H 'Content-Type: application/json' \
    -H 'Accept: application/json, text/event-stream' \
    -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}' "$U" |
    tr -d '\r' | awk -F': ' 'tolower($1)=="mcp-session-id"{print $2}'
}
SA=$(session "$A"); SM=$(session "$M")
for s in "$SA:$A" "$SM:$M"; do
  curl -s -o /dev/null -H "Authorization: Bearer ${s#*:}" -H "Mcp-Session-Id: ${s%%:*}" -H 'Content-Type: application/json' \
    -H 'Accept: application/json, text/event-stream' -d '{"jsonrpc":"2.0","method":"notifications/initialized"}' "$U"
done
n=10
call() { # $1 admin|member, $2 tool, $3 arguments (JSON) -> prints result JSON {isError, text}
  local b s; if [ "$1" = admin ]; then b=$A s=$SA; else b=$M s=$SM; fi
  n=$((n + 1))
  curl -s -H "Authorization: Bearer $b" -H "Mcp-Session-Id: $s" -H 'Content-Type: application/json' \
    -H 'Accept: application/json, text/event-stream' \
    -d "$(jq -nc --arg t "$2" --argjson a "$3" --argjson id $n '{jsonrpc:"2.0",id:$id,method:"tools/call",params:{name:$t,arguments:$a}}')" "$U" |
    sed -n 's/^data: //p' | jq -c '{isError: (.result.isError // false), text: ([.result.content[]?.text] | join("")), error: .error.message}'
}
fails=0
check() { # $1 name, $2 result, $3 jq condition on it
  if echo "$2" | jq -e "$3" >/dev/null; then echo "ok   $1"; else echo "FAIL $1: $2"; fails=$((fails + 1)); fi
}
text() { echo "$1" | jq -r .text; }

r=$(call admin site_overview '{}'); check "overview lists pages" "$r" '.text | test("a-propos.md")'
r=$(call admin site_read '{"path":"creations/bague-en-or/louise"}'); check "read a piece" "$r" '.text | test("price:")'
r=$(call admin site_read '{"path":"../../etc/passwd"}'); check "read refuses .." "$r" '.isError'
r=$(call admin page_edit '{"proposal":"nope","path":"a-propos.md","set":{"lead":"x"}}'); check "unknown proposal" "$r" '.isError'

r=$(call member proposal_start '{"title":"Prix de Louise et nouveau collier"}'); check "member starts a proposal" "$r" '.isError | not'
P=$(text "$r" | sed -n 's/^proposal `\([^`]*\)`.*/\1/p'); echo "     proposal: $P"
r=$(call member piece_upsert "$(jq -nc --arg p "$P" '{proposal:$p,collection:"bague-en-or",slug:"louise",set:{price:690},summary:"Louise passe à 690 CHF"}')")
check "piece_upsert changes a price" "$r" '.text | test("price: 690")'
r=$(call member piece_upsert "$(jq -nc --arg p "$P" '{proposal:$p,collection:"collier",slug:"perle-de-pluie",set:{title:"Perle de pluie",price:420.0,materials:"Argent 925",weight:50},body:"Un collier tout en douceur."}')")
check "piece_upsert creates a piece (420.0 -> 420)" "$r" '(.text | test("created")) and (.text | test("price: 420\n"))'
r=$(call member piece_upsert "$(jq -nc --arg p "$P" '{proposal:$p,collection:"bague-en-or",slug:"louise",set:{price:"690 CHF"}}')")
check "price must be a number" "$r" '.isError'
r=$(call member page_edit "$(jq -nc --arg p "$P" '{proposal:$p,path:"a-propos.md",set:"{\"lead\":\"Deux orfèvres, un atelier.\"}"}')")
check "page_edit with set as a JSON string" "$r" '.text | test("Deux orfèvres")'
r=$(call member piece_upsert "$(jq -nc --arg p "$P" '{proposal:$p,collection:"..",slug:"x",set:{title:"x"}}')")
check "piece_upsert refuses a .. collection" "$r" '.isError'
r=$(call member piece_upsert '{"proposal":"../../etc","collection":"collier","slug":"x","set":{"title":"x"}}')
check "piece_upsert refuses an unknown proposal" "$r" '.isError and (.text | test("unknown proposal"))'
r=$(call member page_edit "$(jq -nc --arg p "$P" '{proposal:$p,path:"../../../../.git/config",set:{title:"x"},create:true}')")
check "page_edit stays inside content/" "$r" '.isError'
r=$(call member page_edit "$(jq -nc --arg p "$P" '{proposal:$p,path:"nouvelle-page.md",set:{lead:"x"}}')")
check "page_edit refuses a missing page without create" "$r" '.isError'
r=$(call admin site_read '{"path":"creations/bague-en-or/louise"}'); check "live site unchanged" "$r" '.text | test("price: 640")'

r=$(call member proposal_preview "$(jq -nc --arg p "$P" '{proposal:$p}')"); check "preview builds" "$r" '.text | test("https://preview.test/[0-9a-f]{32}/")'
tok=$(text "$r" | grep -o 'https://preview.test/[0-9a-f]*/' | head -1 | cut -d/ -f4)
check "preview has the new piece" "{}" "$(test -f "$t/www/preview/$tok/creations/collier/perle-de-pluie/index.html" && echo true || echo false)"
check "preview built for the host root (links as live)" "{}" "$(grep -q 'href=/creations/' "$t/www/preview/$tok/index.html" && ! grep -q "/$tok/" "$t/www/preview/$tok/index.html" && echo true || echo false)"

r=$(call member proposal_publish "$(jq -nc --arg p "$P" '{proposal:$p}')"); check "member cannot publish" "$r" '.isError and (.text | test("not an admin"))'
r=$(call admin proposal_publish "$(jq -nc --arg p "$P" '{proposal:$p}')"); check "admin publishes" "$r" '(.isError | not) and (.text | test("local only"))'
check "live current -> release with the change" "{}" "$(grep -q 690 "$t/www/live/current/creations/bague-en-or/louise/index.html" && echo true || echo false)"
check "preview removed after publish" "{}" "$( [ ! -e "$t/www/preview/$tok" ] && echo true || echo false)"
check "merge commit authored by the approver" "{}" "$(git -C "$t/ws" log -1 --format='%an %s' | grep -q '^aline Publish: Prix de Louise' && echo true || echo false)"
check "edits authored by the member" "{}" "$(git -C "$t/ws" log --format=%an -3 HEAD^2 | grep -qx dana && echo true || echo false)"
r=$(call admin site_read '{"path":"creations/bague-en-or/louise"}'); check "live site has the change" "$r" '.text | test("price: 690")'

r=$(call admin proposal_start '{"title":"Essai à jeter"}'); Q=$(text "$r" | sed -n 's/^proposal `\([^`]*\)`.*/\1/p')
r=$(call admin page_delete "$(jq -nc --arg p "$Q" '{proposal:$p,path:"creations/collier"}')"); check "section with pages is protected" "$r" '.isError'
r=$(call admin proposal_discard "$(jq -nc --arg p "$Q" '{proposal:$p}')"); check "discard" "$r" '.isError | not'
r=$(call admin site_overview '{}'); check "no open proposal left" "$r" '.text | test("Open proposals: none")'
check "no worktree left" "{}" "$( [ "$(git -C "$t/ws" worktree list | wc -l)" = 1 ] && echo true || echo false)"

echo; [ $fails = 0 ] && echo "all checks passed" || { echo "$fails check(s) failed"; exit 1; }
