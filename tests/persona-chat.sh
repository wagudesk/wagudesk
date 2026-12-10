#!/bin/sh
# Persona check: one conversation through the gateway (as a member), with
# the team's agent, printed for a human to judge the tone. Messages:
# tests/persona-messages.txt (one per line). Runs in a throwaway container
# (tests/run-persona.sh).
#   $L/$P = login/password (env)
set -eu
apk add --no-cache curl jq >/dev/null
U="http://gateway/api/v1"
uuid() { cat /proc/sys/kernel/random/uuid; }
c() { curl -s -u "$L:$P" -H 'Content-Type: application/json' "$@"; }
name=$(c "$U/me" | jq -r '.assistant // "Wagu"')
t=$(uuid)
c -X PUT "$U/threads/$t" >/dev/null
n=0
while IFS= read -r msg; do
  [ -z "$msg" ] && continue
  n=$((n+1))
  printf '\n━━━ %s ▸ %s\n' "$L" "$msg"
  c -d "$(jq -n --arg id "$(uuid)" --arg m "$msg" '{id:$id, text:$m}')" "$U/threads/$t/messages" >/dev/null
  reply=
  for i in $(seq 1 60); do
    sleep 3
    th=$(c "$U/threads/$t")
    [ "$(echo "$th" | jq -r .running)" = false ] || continue
    # The last assistant message after the last user message.
    reply=$(echo "$th" | jq -r '.messages | (map(.role) | rindex("user")) as $u | .[$u+1:] | [.[] | select(.role=="assistant") | .parts[]? | select(.type=="text") | .text] | join("\n")')
    break
  done
  printf '━━━ %s ▸\n%s\n' "$name" "${reply:-<no reply after 180 s>}"
done < /messages.txt
echo
echo "thread $t ($n messages)"
