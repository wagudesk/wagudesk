#!/bin/sh
# Persona check: one conversation through the gateway (as a member), printed
# for a human to judge the tone. Messages: tests/persona-messages.txt (one
# per line). Runs in a throwaway container (tests/run-persona.sh).
#   $L/$P = login/password (env)
set -eu
apk add --no-cache curl jq >/dev/null
U="http://gateway/api/webchat/v2"
uuid() { cat /proc/sys/kernel/random/uuid; }
c() { curl -s -u "$L:$P" -H 'Content-Type: application/json' "$@"; }
ch=$(c "$U/session" | jq -r .session_channel_extension_id)
t=$(c -d "{\"client_action_id\":\"$(uuid)\",\"title\":\"persona check\"}" "$U/threads" | jq -r '.thread_id // .thread.thread_id')
n=0
while IFS= read -r msg; do
  [ -z "$msg" ] && continue
  n=$((n+1))
  printf '\n━━━ %s ▸ %s\n' "$L" "$msg"
  before=$(c "$U/threads/$t/timeline" | jq '[.messages[] | select(.kind=="assistant" and .status=="finalized")] | length')
  c -d "$(jq -n --arg id "$(uuid)" --arg t "$t" --arg m "$msg" '{client_action_id:$id, thread_id:$t, content:$m}')" "$U/channels/$ch/messages" >/dev/null
  reply=
  for i in $(seq 1 60); do
    sleep 3
    tl=$(c "$U/threads/$t/timeline")
    now=$(echo "$tl" | jq '[.messages[] | select(.kind=="assistant" and .status=="finalized")] | length')
    if [ "$now" -gt "$before" ]; then
      reply=$(echo "$tl" | jq -r '[.messages[] | select(.kind=="assistant" and .status=="finalized") | .content] | last')
      break
    fi
  done
  printf '━━━ Wagu ▸\n%s\n' "${reply:-<no reply after 180 s>}"
done < /messages.txt
echo
echo "thread $t ($n messages)"
