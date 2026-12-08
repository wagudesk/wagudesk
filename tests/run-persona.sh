#!/usr/bin/env bash
# Persona conversation as a user, through the gateway of a local stack:
#   tests/run-persona.sh <customer> <login> [messages file]
# Password from gopass (wagudesk/<customer>/login/<login>) via the environment.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
c=$1 L=$2 msgs=$(realpath "${3:-$here/persona-messages.txt}")
P=$(gopass show -o "wagudesk/$c/login/$L" </dev/null)
export L P
exec docker run --rm -e L -e P --network "wagudesk-${c}_default" \
  -v "$here/persona-chat.sh:/test.sh:ro" -v "$msgs:/messages.txt:ro" alpine:3.20 sh /test.sh
