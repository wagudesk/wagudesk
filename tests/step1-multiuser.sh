#!/bin/sh
# Step 1 go/no-go: several users in ONE IronClaw instance (one customer).
# Runs in a throwaway container on the stack's network (tests/run.sh):
#   $T = operator token (env), $U = base URL. Prints no token.
# Creates throwaway users (@boite-x.test) in that instance.
# Checks: users created by the admin API, per-user tokens authenticate,
# threads are per-user, a member cannot use admin routes, projects can be
# shared between users.
set -eu
apk add --no-cache curl jq >/dev/null
U="${U:-http://ironclaw:3000/api/webchat/v2}"
pass=0 fail=0
ok()  { pass=$((pass+1)); echo "  ok   $*"; }
ko()  { fail=$((fail+1)); echo "  FAIL $*"; }
req() { # req <token> <method> <path> [json] -> body; status in /tmp/st
  tok=$1 m=$2 p=$3; shift 3
  curl -s -o /tmp/body -w '%{http_code}' -X "$m" -H "Authorization: Bearer $tok" \
    -H 'Content-Type: application/json' ${1:+-d "$1"} "$U$p" >/tmp/st || echo 000 >/tmp/st
  cat /tmp/body
}
st() { cat /tmp/st; }

run=$(date +%s)
echo "== users (run $run)"
for who in alice:admin bob:member carol:member; do
  n=${who%%:*} r=${who#*:}
  req "$T" POST /admin/users "{\"role\":\"$r\",\"email\":\"$n-$run@boite-x.test\",\"display_name\":\"$n\"}" >/tmp/u.$n
  [ "$(st)" = 200 ] && ok "create $n ($r)" || { ko "create $n: $(st) $(head -c 200 /tmp/u.$n)"; continue; }
  jq -r .api_token /tmp/u.$n >/tmp/tok.$n
  jq -r .user.user_id /tmp/u.$n >/tmp/id.$n
done
A=$(cat /tmp/tok.alice) B=$(cat /tmp/tok.bob) C=$(cat /tmp/tok.carol)

echo "== per-user tokens"
for n in alice bob carol; do
  body=$(req "$(cat /tmp/tok.$n)" GET /session)
  [ "$(st)" = 200 ] && ok "$n session: $(echo "$body" | jq -c '{user_id: (.user_id // .user.user_id // .session.user_id), role: (.role // .user.role)}' 2>/dev/null | head -c 160)" \
                    || ko "$n session: $(st) $(echo "$body" | head -c 200)"
done

echo "== threads are per-user"
tb=$(req "$B" POST /threads "{\"title\":\"bob private\",\"client_action_id\":\"$(cat /proc/sys/kernel/random/uuid)\"}")
[ "$(st)" = 200 ] || [ "$(st)" = 201 ] && ok "bob creates a thread" || ko "bob creates a thread: $(st) $(echo "$tb" | head -c 300)"
bt=$(echo "$tb" | jq -r '.thread_id // .thread.thread_id // .id // empty')
echo "     thread: ${bt:-?}"
req "$B" GET /threads | jq -e --arg t "$bt" '[.. | strings] | index($t)' >/dev/null && ok "bob lists his thread" || ko "bob does not see his thread"
req "$C" GET /threads | jq -e --arg t "$bt" '[.. | strings] | index($t) | not' >/dev/null && ok "carol does not list bob's thread" || ko "carol sees bob's thread"
if [ -n "$bt" ]; then
  req "$C" GET "/threads/$bt/timeline" >/dev/null
  case $(st) in 403|404) ok "carol cannot read bob's timeline ($(st))";; *) ko "carol reads bob's timeline: $(st)";; esac
fi

echo "== roles"
req "$B" GET /admin/users >/dev/null
case $(st) in 401|403) ok "member bob: admin/users refused ($(st))";; *) ko "member bob: admin/users -> $(st)";; esac
req "$A" GET /admin/users >/dev/null
[ "$(st)" = 200 ] && ok "admin alice: admin/users allowed" || ko "admin alice: admin/users -> $(st)"

echo "== shared project"
pb=$(req "$A" POST /projects '{"name":"site boite-x"}')
case $(st) in 200|201) ok "alice creates a project";; *) ko "alice creates a project: $(st) $(echo "$pb" | head -c 300)";; esac
pid=$(echo "$pb" | jq -r '.project_id // .project.project_id // .id // empty')
echo "     project: ${pid:-?}"
if [ -n "$pid" ]; then
  mb=$(req "$A" POST "/projects/$pid/members" "{\"user_id\":\"$(cat /tmp/id.bob)\",\"role\":\"editor\"}")
  case $(st) in 200|201|204) ok "alice adds bob";; *) ko "alice adds bob: $(st) $(echo "$mb" | head -c 300)";; esac
  req "$B" GET /projects | jq -e --arg p "$pid" '[.. | strings] | index($p)' >/dev/null && ok "bob sees the project" || ko "bob does not see the project"
  req "$C" GET /projects | jq -e --arg p "$pid" '[.. | strings] | index($p) | not' >/dev/null && ok "carol does not see it" || ko "carol sees the project"
fi

echo "== LLM (operator)"
lb=$(req "$T" GET /llm/providers)
[ "$(st)" = 200 ] && ok "LLM providers: $(echo "$lb" | jq -c '[.. | objects | select(.active? == true or .is_active? == true)] | .[0] // .' | head -c 300)" || ko "llm/providers: $(st)"

echo "== chat turn (bob, through the session channel)"
ch=$(req "$B" GET /session | jq -r .session_channel_extension_id)
req "$B" POST "/channels/$ch/messages" "{\"client_action_id\":\"$(cat /proc/sys/kernel/random/uuid)\",\"thread_id\":\"$bt\",\"content\":\"Réponds uniquement le mot: pong\"}" >/dev/null
[ "$(st)" = 200 ] && ok "message submitted on channel $ch" || ko "message: $(st)"
reply=
for i in $(seq 1 40); do
  sleep 3
  reply=$(req "$B" GET "/threads/$bt/timeline" | jq -r '[.messages[] | select(.kind=="assistant" and .status=="finalized") | .content] | last // empty')
  [ -n "$reply" ] && break
done
echo "$reply" | grep -qi pong && ok "assistant replied: $(echo "$reply" | head -c 80)" || ko "no 'pong' reply: $(echo "$reply" | head -c 200)"

echo "passed=$pass failed=$fail"
[ "$fail" = 0 ]
