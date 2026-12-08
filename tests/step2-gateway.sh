#!/bin/sh
# Step 2: a customer's users through the login gateway only (as a browser).
# Runs in a throwaway container on the stack network (tests/run-gateway.sh):
#   $L1/$P1 = an admin's login/password, $L2/$P2 = a member's (env).
# Checks: no/wrong credentials refused, each login is its own IronClaw user,
# roles, thread isolation, the WebUI is served, one chat turn.
set -eu
apk add --no-cache curl jq >/dev/null
G="${G:-http://gateway}"
U="$G/api/webchat/v2"
pass=0 fail=0
ok() { pass=$((pass+1)); echo "  ok   $*"; }
ko() { fail=$((fail+1)); echo "  FAIL $*"; }
# req <login:password|-> <method> <path> [json] -> body; status in /tmp/st
req() {
  cred=$1 m=$2 p=$3; shift 3
  if [ "$cred" = - ]; then a=""; else a="-u $cred"; fi
  # shellcheck disable=SC2086
  curl -s -o /tmp/body -w '%{http_code}' -X "$m" $a -H 'Content-Type: application/json' \
    ${1:+-d "$1"} "$p" >/tmp/st || echo 000 >/tmp/st
  cat /tmp/body
}
st() { cat /tmp/st; }
A="$L1:$P1" D="$L2:$P2"
uuid() { cat /proc/sys/kernel/random/uuid; }

echo "== gateway"
req - GET "$U/session" >/dev/null; [ "$(st)" = 401 ] && ok "no credentials: 401" || ko "no credentials: $(st)"
req "$L1:wrong" GET "$U/session" >/dev/null; [ "$(st)" = 401 ] && ok "wrong password: 401" || ko "wrong password: $(st)"
req "$A" GET "$G/" | grep -qi '<html' && [ "$(st)" = 200 ] && ok "WebUI served to $L1" || ko "WebUI: $(st)"

echo "== browser path: boot.js -> gateway key"
boot=$(req "$A" GET "$G/__wgd/boot.js"); [ "$(st)" = 200 ] || ko "boot.js: $(st)"
ka=$(echo "$boot" | grep -o 'wgk_[0-9a-f]*'); [ -n "$ka" ] && ok "boot.js gives $L1 a gateway key" || ko "no key in boot.js"
req - GET "$G/__wgd/boot.js" >/dev/null; [ "$(st)" = 401 ] && ok "boot.js without credentials: 401" || ko "boot.js anonymous: $(st)"
req "$A" GET "$G/" | grep -q '/__wgd/boot.js' && ok "boot script injected in the WebUI page" || ko "boot script not injected"
kb() { curl -s -o /tmp/body -w '%{http_code}' -H "Authorization: Bearer $1" "$U/session" >/tmp/st; cat /tmp/body; }
sk=$(kb "$ka"); [ "$(st)" = 200 ] && ok "Bearer key -> session $(echo "$sk" | jq -r .user_id | head -c 8)…" || ko "Bearer key: $(st)"
kb "wgk_bogus" >/dev/null; case $(st) in 401|403) ok "unknown key refused ($(st))";; *) ko "unknown key: $(st)";; esac

echo "== identities"
sa=$(req "$A" GET "$U/session"); [ "$(st)" = 200 ] || ko "$L1 session: $(st)"
sd=$(req "$D" GET "$U/session"); [ "$(st)" = 200 ] || ko "$L2 session: $(st)"
ia=$(echo "$sa" | jq -r .user_id) id=$(echo "$sd" | jq -r .user_id)
[ -n "$ia" ] && [ -n "$id" ] && [ "$ia" != "$id" ] && ok "$L1 and $L2 are distinct users" || ko "same or empty user ids: $ia / $id"
[ "$(echo "$sk" | jq -r .user_id)" = "$ia" ] && ok "key session is $L1" || ko "key session is not $L1"

echo "== roles"
req "$A" GET "$U/admin/users" >/dev/null; [ "$(st)" = 200 ] && ok "$L1 (admin): admin/users 200" || ko "$L1 admin/users: $(st)"
req "$D" GET "$U/admin/users" >/dev/null; case $(st) in 401|403) ok "$L2 (member): admin/users $(st)";; *) ko "$L2 admin/users: $(st)";; esac

echo "== threads"
ta=$(req "$A" POST "$U/threads" "{\"title\":\"aline privé\",\"client_action_id\":\"$(uuid)\"}" | jq -r '.thread_id // .thread.thread_id // empty')
[ -n "$ta" ] && ok "$L1 creates a thread" || ko "$L1 thread: $(st)"
req "$D" GET "$U/threads" | jq -e --arg t "$ta" '[.. | strings] | index($t) | not' >/dev/null && ok "$L2 does not list it" || ko "$L2 sees $L1's thread"
req "$D" GET "$U/threads/$ta/timeline" >/dev/null; case $(st) in 403|404) ok "$L2 cannot read it ($(st))";; *) ko "$L2 reads it: $(st)";; esac

echo "== chat ($L2)"
td=$(req "$D" POST "$U/threads" "{\"client_action_id\":\"$(uuid)\"}" | jq -r '.thread_id // .thread.thread_id // empty')
ch=$(echo "$sd" | jq -r .session_channel_extension_id)
req "$D" POST "$U/channels/$ch/messages" "{\"client_action_id\":\"$(uuid)\",\"thread_id\":\"$td\",\"content\":\"Réponds uniquement le mot: pong\"}" >/dev/null
[ "$(st)" = 200 ] && ok "message submitted" || ko "message: $(st)"
reply=
for i in $(seq 1 40); do
  sleep 3
  reply=$(req "$D" GET "$U/threads/$td/timeline" | jq -r '[.messages[] | select(.kind=="assistant" and .status=="finalized") | .content] | last // empty')
  [ -n "$reply" ] && break
done
echo "$reply" | grep -qi pong && ok "assistant replied: $(echo "$reply" | head -c 60)" || ko "no reply: $(echo "$reply" | head -c 200)"

echo "passed=$pass failed=$fail"
[ "$fail" = 0 ]
