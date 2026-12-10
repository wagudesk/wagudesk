#!/usr/bin/env bash
# The code workspace in headless Chromium on a local stack (basic auth):
# tests/workspace-browser.mjs. usage:
#   CHROMIUM=… PUPPETEER=… tests/workspace-browser.sh <customer> <login>
# The password: gopass wagudesk/<customer>/login/<login>, or PASSWORD; the
# user's MCP bearer (the proposal, through mcp-site): gopass
# wagudesk/<customer>/mcp/<login>, or MCP_BEARER.
# The git access to the workspace repository: a token from mcp-git, asked
# inside the agent's container (its INTERNAL_KEY never leaves it), unless
# LLM_CONTROL is set (a fake model, tests/fake-llm.mjs: the clone goes
# through the chat and vm_git_clone). WGD_ROOT: the root holding .data/
# (default: this repository). The stack must be up (`wgd up <customer>`).
set -euo pipefail
id=$1 login=$2
here=$(cd "$(dirname "$0")" && pwd)
root=${WGD_ROOT:-$(cd "$here/.." && pwd)}
env_file="$root/.data/customers/$id/customer.env"
port=$(grep '^PORT=' "$env_file" | cut -d= -f2)
email=$(awk -v l="$login" '/^\[\[users\]\]/{e=""} /^email *=/{gsub(/[" ]/,"",$0); sub(/^email=/,"",$0); e=$0} /^login *=/{gsub(/[" ]/,"",$0); sub(/^login=/,"",$0); if ($0==l) {print e; exit}}' "$root/.data/customers/$id/ws/customer.toml")
role=$(awk -v l="$login" '/^\[\[users\]\]/{r=""} /^role *=/{gsub(/[" ]/,"",$0); sub(/^role=/,"",$0); r=$0} /^login *=/{gsub(/[" ]/,"",$0); sub(/^login=/,"",$0); if ($0==l) {print r; exit}}' "$root/.data/customers/$id/ws/customer.toml")
[ -n "$email" ] || { echo "no user with login $login in customer.toml" >&2; exit 2; }
PASSWORD=${PASSWORD:-$(gopass show -o "wagudesk/$id/login/$login")}
MCP_BEARER=${MCP_BEARER:-$(gopass show -o "wagudesk/$id/mcp/$login")}
site_ip=$(grep '^MCP_IP=' "$env_file" | cut -d= -f2)
if [ -z "${LLM_CONTROL:-}" ]; then
  # Same request as the agent's vm_git_clone (agent/src/vm/gitlink.rs).
  GIT_TOKEN=$(docker exec -e WHO="{\"who\":{\"login\":\"$login\",\"email\":\"$email\",\"role\":\"$role\"},\"repos\":[\"workspace\"]}" \
    "wagudesk-$id-agent-1" sh -c 'wget -qO- --header "x-wgd-internal-key: $INTERNAL_KEY" --header "Content-Type: application/json" --post-data "$WHO" "$GIT_URL/internal/token"' \
    | sed -n 's/.*"token":"\([^"]*\)".*/\1/p')
  [ -n "$GIT_TOKEN" ] || { echo "no token from mcp-git" >&2; exit 1; }
  export GIT_TOKEN
fi
PASSWORD="$PASSWORD" MCP_BEARER="$MCP_BEARER" SITE_MCP="http://$site_ip:8000/mcp" CHAT="http://127.0.0.1:$port" LOGIN="$login" CUSTOMER="$id" \
  exec node "$here/workspace-browser.mjs"
