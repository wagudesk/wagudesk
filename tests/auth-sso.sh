#!/usr/bin/env bash
# Sign-in by wgd-auth, end to end on a local stack (tests/auth-sso.mjs):
# a fake OpenID provider in a container on wgd-auth's network, a local
# wgd-auth with it as only provider, the customer's gateway switched to it
# (WGD_AUTH=sso). At the end the stack goes back to basic auth.
# usage: CHROMIUM=… PUPPETEER=… tests/auth-sso.sh <customer> <member email> <login>
set -euo pipefail
id=$1 member=$2 login=$3
root=$(cd "$(dirname "$0")/.." && pwd)
wgd="$root/cp/target/release/wgd"
idp=172.30.250.20
secret=$(head -c 18 /dev/urandom | base64 | tr -d '/+=')
export WGD_AUTH=sso
export WGD_AUTH_PROVIDERS=$(printf '[{"id":"test","name":"Test","issuer":"http://%s:8080","client_id":"wgd-test","client_secret":"%s"}]' "$idp" "$secret" | base64 -w0)

cleanup() {
  docker rm -f wgd-fake-oidc >/dev/null 2>&1 || true
  echo "== back to basic auth"
  unset WGD_AUTH
  "$wgd" up "$id" >/dev/null && "$wgd" sync-users "$id" >/dev/null
}
trap cleanup EXIT

echo "== wgd-auth (local)"
"$wgd" auth up
docker rm -f wgd-fake-oidc >/dev/null 2>&1 || true
docker run -d --name wgd-fake-oidc --network wagudesk-auth_default --ip "$idp" \
  -e ISSUER="http://$idp:8080" -e CLIENT_ID=wgd-test -e CLIENT_SECRET="$secret" \
  -v "$root/tests/fake-oidc.mjs:/fake-oidc.mjs:ro" node:22-alpine node /fake-oidc.mjs >/dev/null
echo "== $id with WGD_AUTH=sso"
"$wgd" up "$id"
"$wgd" sync-users "$id"
port=$(grep '^PORT=' "$root/.data/customers/$id/customer.env" | cut -d= -f2)
for i in $(seq 30); do curl -sf "http://$idp:8080/.well-known/openid-configuration" >/dev/null && break; sleep 0.5; done

PASSWORD=$(gopass show -o "wagudesk/$id/login/$login") CUSTOMER="$id" \
  CHAT="http://127.0.0.1:$port" AUTH="http://172.30.250.10:8000" MEMBER="$member" LOGIN="$login" \
  USERS_FILE="$root/.data/auth/users.json" node "$root/tests/auth-sso.mjs"
