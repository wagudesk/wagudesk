#!/usr/bin/env bash
# Run a test script in a throwaway container on a customer stack's network.
#   tests/run.sh tests/step1-multiuser.sh <customer>
# The operator token goes from .data/customers/<id>/customer.env to the
# container through the environment (never on a command line, never printed).
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
script=$(realpath "$1"); customer=${2:?customer id}
T=$(sed -n 's/^IRONCLAW_WEBUI_TOKEN=//p' "$here/.data/customers/$customer/customer.env")
export T
exec docker run --rm -e T --network "wagudesk-${customer}_default" \
  -v "$script:/test.sh:ro" alpine:3.20 sh /test.sh
