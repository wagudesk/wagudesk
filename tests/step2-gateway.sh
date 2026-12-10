#!/bin/sh
# Step 2: a customer's users through the login gateway only (as a browser),
# to the team's agent (wgd-agent). Runs in a throwaway container on the
# stack network (tests/run-gateway.sh), basic auth (a local stack):
#   $L1/$P1 = an admin's login/password, $L2/$P2 = a member's (env).
# Checks: no/wrong credentials refused, the chat page is served, each login
# is its own member with its role, a forged X-Wgd-User changes nothing,
# thread isolation, /v2/ redirects, one chat turn with the real model.
set -eu
apk add --no-cache curl jq >/dev/null
G="${G:-http://gateway}"
U="$G/api/v1"
pass=0 fail=0
ok() { pass=$((pass+1)); echo "  ok   $*"; }
ko() { fail=$((fail+1)); echo "  FAIL $*"; }
# req <login:password|-> <method> <url> [json] -> body; status in /tmp/st
req() {
  cred=$1 m=$2 p=$3; shift 3
  if [ "$cred" = - ]; then a=""; else a="-u $cred"; fi
  # shellcheck disable=SC2086
  curl -s -o /tmp/body -w '%{http_code}' -X "$m" $a -H 'Content-Type: application/json' \
    ${H:+-H "$H"} ${1:+-d "$1"} "$p" >/tmp/st || echo 000 >/tmp/st
  cat /tmp/body
}
st() { cat /tmp/st; }
A="$L1:$P1" D="$L2:$P2"
uuid() { cat /proc/sys/kernel/random/uuid; }

echo "== gateway"
req - GET "$U/me" >/dev/null; [ "$(st)" = 401 ] && ok "no credentials: 401" || ko "no credentials: $(st)"
req "$L1:wrong" GET "$U/me" >/dev/null; [ "$(st)" = 401 ] && ok "wrong password: 401" || ko "wrong password: $(st)"
req "$A" GET "$G/" | grep -qi '<html' && [ "$(st)" = 200 ] && ok "chat page served to $L1" || ko "chat page: $(st)"
req - GET "$G/brand/site.webmanifest" | jq -e .name >/dev/null && ok "app manifest served, public (browsers fetch it without credentials)" || ko "manifest: $(st)"
req - GET "$G/api/v1/me" >/dev/null; [ "$(st)" = 401 ] && ok "but not the rest" || ko "anonymous API: $(st)"
req "$A" GET "$G/v2/threads" >/dev/null; [ "$(st)" = 308 ] && ok "/v2/… redirects (308)" || ko "/v2/: $(st)"

echo "== identities and roles"
ma=$(req "$A" GET "$U/me"); [ "$(st)" = 200 ] || ko "$L1 me: $(st)"
md=$(req "$D" GET "$U/me"); [ "$(st)" = 200 ] || ko "$L2 me: $(st)"
[ "$(echo "$ma" | jq -r .login)" = "$L1" ] && [ "$(echo "$md" | jq -r .login)" = "$L2" ] && ok "$L1 and $L2 are themselves" || ko "logins: $(echo "$ma" | jq -c .) / $(echo "$md" | jq -c .)"
echo "$ma $md" | jq -s -e '.[0].role == "admin" and .[1].role != "admin"' >/dev/null && ok "roles: $L1 admin, $L2 $(echo "$md" | jq -r .role)" || ko "roles: $(echo "$ma" | jq -r .role) / $(echo "$md" | jq -r .role)"
forged=$(H="X-Wgd-User: $L1" req "$D" GET "$U/me")
[ "$(echo "$forged" | jq -r .login)" = "$L2" ] && ok "a forged X-Wgd-User is ignored" || ko "forged X-Wgd-User: $(echo "$forged" | jq -c .)"
H="X-Wgd-Gateway-Key: bogus" req "$D" GET "$U/me" >/dev/null; [ "$(st)" = 200 ] && ok "a forged gateway key is replaced" || ko "forged key: $(st)"

echo "== threads"
ta=$(uuid)
req "$A" PUT "$U/threads/$ta" >/dev/null; [ "$(st)" = 200 ] || [ "$(st)" = 201 ] && ok "$L1 creates a thread" || ko "$L1 thread: $(st)"
req "$D" GET "$U/threads" | jq -e --arg t "$ta" '[.threads[].id] | index($t) | not' >/dev/null && ok "$L2 does not list it" || ko "$L2 sees $L1's thread"
req "$D" GET "$U/threads/$ta" >/dev/null; case $(st) in 403|404) ok "$L2 cannot read it ($(st))";; *) ko "$L2 reads it: $(st)";; esac

echo "== chat ($L2)"
td=$(uuid)
req "$D" PUT "$U/threads/$td" >/dev/null
req "$D" POST "$U/threads/$td/messages" "{\"id\":\"$(uuid)\",\"text\":\"Réponds uniquement le mot: pong\"}" >/dev/null
[ "$(st)" = 202 ] && ok "message submitted" || ko "message: $(st)"
reply=
for i in $(seq 1 40); do
  sleep 3
  t=$(req "$D" GET "$U/threads/$td")
  [ "$(echo "$t" | jq -r .running)" = false ] || continue
  reply=$(echo "$t" | jq -r '[.messages[] | select(.role=="assistant") | .parts[]? | select(.type=="text") | .text] | last // empty')
  [ -n "$reply" ] && break
done
echo "$reply" | grep -qi pong && ok "assistant replied: $(echo "$reply" | head -c 60)" || ko "no reply: $(echo "$reply" | head -c 200)"

echo "passed=$pass failed=$fail"
[ "$fail" = 0 ]
