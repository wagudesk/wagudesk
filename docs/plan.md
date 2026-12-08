# PoC plan

Decisions (2026-12-08): MCP servers in Rust (`rmcp`, Streamable HTTP — IronClaw
rejects stdio MCP), sites in Hugo, customer workspaces as private GitHub repos,
secrets with sops + age, everything local with Docker for the PoC.

## Steps

Each step on its own branch, tested before merge.

1. **Go/no-go: multi-user in one instance.** IronClaw 1.4.1 (static musl
   release, sha256-checked) in a container with Postgres; 3 users created via
   `POST /api/webchat/v2/admin/users`; check that threads, memory and extension
   credentials are separated, and what roles `owner`/`admin`/`member` allow.
   Open question: does `hosted-single-tenant` allow several users, or is
   `production` needed?
2. **Control plane + template**: `cp new-customer <id>` creates the private
   GitHub repo from `template/workspace`, an age key, the stack config.
3. **`mcp-site` + preview + skill `update-site`**: e2e "add an article" →
   branch + Hugo build → preview URL in the chat → "publish" (approval) →
   merge → deploy to a local SFTP server.
4. **`mcp-compta`** (Dolibarr REST, container) and **`mcp-mail`** (IMAP/SMTP,
   GreenMail for tests).
5. **`mcp-dns`** (dry-run, then Cloudflare), docs.

## Open questions

- Does an MCP server receive the calling user's identity (audit, "only admin
  may publish")?
- Seeding identity files (`AGENTS.md`, `SOUL.md`…) and skills by script.
- `production` profile: undocumented beyond one line.

## Findings

### Step 1 (2026-12-08, IronClaw 1.4.1) — GO

`tests/run.sh tests/step1-multiuser.sh`: 19/19.

- **One instance per customer is the only model.** The generated
  `config.toml` says tenant / agent / project scopes "land with the identity
  substrate from epic #3036"; `production` is listed but only `local-dev*`
  and `hosted-single-tenant*` are "wired end-to-end". Every session reports
  `tenant_id: reborn-cli`.
- **Several users in one instance work**: `POST /admin/users {role, email,
  display_name}` → `{user, api_token}` (token shown once). Roles `owner`,
  `admin`, `member`; a member gets 403 on `/admin/*`. Threads are per user
  (another user gets 404 on the timeline).
- **Projects are shareable** (`POST /projects`, `POST
  /projects/{id}/members {user_id, role: owner|editor|viewer}`), visible to
  members only — but the session reports `features.reborn_projects: false`:
  the WebUI hides them. To check: how to turn the flag on.
- **Chat by API**: `GET /session` → `session_channel_extension_id`
  (`web-app`); `POST /channels/web-app/messages {client_action_id,
  thread_id, content}`; reply in `GET /threads/{id}/timeline`
  (`messages[kind=assistant,status=finalized]`). Infomaniak
  (`openai_compatible`, Qwen3.8-27B) answers in ~1.5 s.
- **Admin surface found in the binary** (routes): per-user secrets
  (`PUT /admin/users/{id}/secrets/{handle}`), `register-hosted-mcp`, skills
  install, `admin/users/{id}/thread-scrape` (the admin can read users'
  threads; feature `admin_thread_scrape` off by default — say so to
  customers).
- **Watch**: `features.global_auto_approve: true` in the session — must be
  checked before any tool that writes (publish, DNS, send mail).

Deployment gotchas (all in `stack/`):

- `IRONCLAW_REBORN_POSTGRES_RESOURCE_GOVERNOR_SINGLETON=true` is required.
- Postgres must use TLS **with a verifiable cert** (`sslmode=disable` is
  rejected; the filesystem backend verifies the cert even with
  `sslmode=require`): private CA per stack (`stack/pki/init.sh`), trusted
  through `SSL_CERT_FILE`.
- The workspace root defaults to the cwd and must not overlap `<cwd>/skills`:
  `IRONCLAW_REBORN_WORKSPACE_ROOT=$HOME/workspace`.
- `serve` answers health before the runtime is assembled (503 "starting"
  meanwhile); a bad Postgres setup fails only after ~3 min of retries.
- The env-bearer operator token is "intended for single-operator
  deployments": user login in the WebUI (SSO Google/GitHub, or the per-user
  token) is for step 2.
- Never run a second `ironclaw` process (`run`, `repl`) on the same
  database: the resource governor is a singleton.

### Step 2 (2026-12-08) — control plane, template, login

`wgd` (Rust, `cp/`) + `template/workspace` → GitHub org `wagudesk`
(`workspace-template`, `ws-lagouttedor`). `tests/run-gateway.sh lagouttedor
aline dana`: 17/17; WebUI checked in headless Chrome for both users.

- **Fine-grained PAT** for the org needs repository permissions
  *Administration: write* (create repos) **and** *Contents: write* (push).
- **User login without SSO: the Caddy gateway** (`stack/gateway/`), the
  stack's only published port. Basic auth (bcrypt) → the user's IronClaw
  token in `Authorization`. The WebUI shows itself only with a token in
  `sessionStorage` (`ironclaw_token`) and then sends it as a Bearer on API
  calls, which replaces the browser's basic auth: the gateway injects a
  same-origin `/__wgd/boot.js` (its CSP allows `script-src 'self'`, not
  inline) that stores the user's **gateway key** `wgk_…`, swapped for the
  real token by the gateway. IronClaw tokens never reach the browser. Needs
  Caddy with `replace-response` (xcaddy, `stack/gateway/Dockerfile`).
- Secrets in gopass under `wagudesk/<customer>/`: `age`, `users/<email>`
  (IronClaw token), `login/<login>` (password), `gwkey/<login>`.
- Testing gotcha: headless Chrome with `http://user:pw@host/` cannot
  `fetch()` (URLs with credentials are rejected by the Fetch spec); a tiny
  proxy adding basic auth like a browser does is used instead.
- **No Docker port publishing**: under WSL2 `networkingMode=mirrored`,
  ports published by Docker (127.0.0.1 or 0.0.0.0) are unreachable from
  Windows, and 127.0.0.1 ones even from the WSL host; plain host sockets and
  container bridge IPs work. Each stack gets a fixed subnet
  (`172.30.<n>.0/24`, gateway at `.10`) and an `edge` Caddy in
  `network_mode: host` listening on `127.0.0.1:$PORT` → gateway.
- Cosmetic: the WebUI shows "IronClaw / Gateway session" instead of the
  user's display name.
- Still open: `features.reborn_projects` (shared projects hidden in the
  WebUI), `global_auto_approve: true`.

### Step 3 (in progress, 2026-12-08) — hosted MCP

- `mcp/site`: rmcp 3.12 Streamable HTTP server (probe tool `whoami`),
  TLS (rustls/ring) on :443 with a cert from the stack CA
  (`stack/pki/init.sh` now issues `postgres` and `mcp-site`).
- Registering a hosted MCP (per user): `POST /extensions/register-hosted-mcp
  {desired_id, desired_name, endpoint, auth_selection: {kind: no_auth|bearer|oauth|auto}}`
  → `POST /extensions/install {package_ref: {kind: extension, id}}` →
  `POST /extensions/{id}/setup {client_action_id, action: select_auth|submit, payload}`.
- Endpoint must be **https on the default port**.
- **Blocker**: activation fails with `hosted MCP catalog preparation failed:
  policy_denied` for `https://mcp-site/mcp` (private IP on the stack
  network): IronClaw's egress policy denies private IP ranges for hosted MCP.
  No config key found (`ironclaw config list`, env vars in the binary) to
  allow a trusted internal target. Confirmed in the source (v1.4.1): hard-coded
  (see docs/deploy.md). Decision: a public server (quizz-vps, `*.desk.wagu.lu`).
- `mcp-site` behind the public edge (Let's Encrypt) in plain HTTP inside the
  stack; **bearer per user** (`wgd connect-mcp`: token in gopass, SHA-256 in
  `mcp/users.json`, re-read per request) → the tools know the caller (login,
  role): "only the admin publishes" becomes possible.
  `tests/run-mcp-auth.sh lagouttedor`: 6/6.
- `wgd deploy | restore | backup-env | connect-mcp | sync-users --remote |
  set-password --generate` (docs/deploy.md). Strong passwords enforced for a
  deployed stack (>= 16 chars).
