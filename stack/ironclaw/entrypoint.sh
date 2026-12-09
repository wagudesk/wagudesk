#!/bin/sh
# Every start: write config.toml (Postgres storage, LLM slot; IronClaw adds
# nothing to it, so an LLM change of wagudesk.toml reaches existing stacks).
# First start: onboard (non-interactive: home, providers.json, completion
# marker; it keeps config.toml). Then serve on all interfaces of the container.
# Secrets are only referenced by env var NAME (IronClaw rejects raw values).
#   IRONCLAW_REBORN_PROFILE, IRONCLAW_REBORN_POSTGRES_URL,
#   IRONCLAW_REBORN_SECRET_MASTER_KEY, IRONCLAW_REBORN_WEBUI_TOKEN,
#   LLM_PROVIDER, LLM_BASE_URL (optional for providers that know theirs),
#   LLM_MODEL, LLM_API_KEY
set -eu
home="$HOME/.ironclaw/reborn"
cfg="$home/config.toml"
mkdir -p "$home"
base_url=""
[ -n "${LLM_BASE_URL:-}" ] && base_url="base_url    = \"${LLM_BASE_URL}\""
cat >"$cfg.tmp" <<EOF
# wagudesk: written at every start (stack/ironclaw/entrypoint.sh)
api_version = "ironclaw.runtime/v1"

[boot]
profile = "${IRONCLAW_REBORN_PROFILE:-hosted-single-tenant}"

[identity]
default_owner = "reborn-cli"

[runner]
heartbeat_interval_secs = 15
poll_interval_ms        = 200

[skills]
regex_activation_enabled = true

[storage]
backend               = "postgres"
url_env               = "IRONCLAW_REBORN_POSTGRES_URL"
secret_master_key_env = "IRONCLAW_REBORN_SECRET_MASTER_KEY"
pool_max_size         = 4

[llm.default]
provider_id = "${LLM_PROVIDER:-openai_compatible}"
${base_url}
model       = "${LLM_MODEL:?}"
api_key_env = "LLM_API_KEY"
EOF
mv "$cfg.tmp" "$cfg"
if [ ! -e "$home/.onboard-completed.json" ]; then
  ironclaw onboard --no-service </dev/null
fi
# The customer's assistant persona (`wgd persona`), mounted read-only: it
# replaces IronClaw's default system prompt (SYSTEM.md, re-read every turn).
persona=/etc/wgd/persona/SYSTEM.md
if [ -f "$persona" ]; then
  dest="$home/${IRONCLAW_REBORN_PROFILE:-hosted-single-tenant}/system/prompts/default-system.md"
  mkdir -p "$(dirname "$dest")" && cp "$persona" "$dest.tmp" && mv "$dest.tmp" "$dest"
fi

# Its workspace root (default: the cwd, "/" here) must not overlap its skill
# root (<cwd>/skills).
export IRONCLAW_REBORN_WORKSPACE_ROOT="${IRONCLAW_REBORN_WORKSPACE_ROOT:-$HOME/workspace}"
mkdir -p "$IRONCLAW_REBORN_WORKSPACE_ROOT"
cd "$HOME"
exec ironclaw serve --host 0.0.0.0 --port 3000
