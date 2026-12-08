#!/bin/sh
# First start: onboard (non-interactive, no OS service), then serve on all
# interfaces of the container. Profile, Postgres URL, master key and WebUI
# token come from the environment (compose). TODO step 1: confirm the exact
# variable names against `ironclaw profile` / `ironclaw config`.
set -eu
if [ ! -e "$HOME/.ironclaw/reborn/config.toml" ]; then
  ironclaw onboard --no-service </dev/null
fi
exec ironclaw serve --host 0.0.0.0 --port 3000
