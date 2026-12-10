#!/usr/bin/env bash
# Gateway test for a customer: tests/run-gateway.sh <customer> <admin-login> <member-login>
# Passwords come from gopass (wagudesk/<customer>/login/<login>), or P1/P2
# when set (a stack whose secrets are in a vault), through the environment,
# never on a command line.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
c=$1 L1=$2 L2=$3
P1=${P1:-$(gopass show -o "wagudesk/$c/login/$L1")}
P2=${P2:-$(gopass show -o "wagudesk/$c/login/$L2")}
export L1 L2 P1 P2
exec docker run --rm -e L1 -e L2 -e P1 -e P2 --network "wagudesk-${c}_default" \
  -v "$here/step2-gateway.sh:/test.sh:ro" alpine:3.20 sh /test.sh
