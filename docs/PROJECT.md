# wagudesk — project documentation

State: 2026-12-08, `main` (steps 1–2 done, step 3 groundwork merged).
Repo: `github.com/wagudesk/wagudesk` (private). Companion docs:
[plan.md](plan.md) (steps, findings log), [deploy.md](deploy.md) (server
procedure).

## Contents

1. [What and why](#1-what-and-why)
2. [Architecture](#2-architecture)
3. [Repository layout](#3-repository-layout)
4. [The customer stack](#4-the-customer-stack)
5. [Networking](#5-networking)
6. [Authentication and identity](#6-authentication-and-identity)
7. [Secrets](#7-secrets)
8. [The control plane: `wgd`](#8-the-control-plane-wgd)
9. [The customer workspace](#9-the-customer-workspace)
10. [The site theme (Hugo "atelier")](#10-the-site-theme-hugo-atelier)
11. [mcp-site](#11-mcp-site)
11a. [mcp-git (the code repositories)](#11a-mcp-git-the-code-repositories)
11b. [The assistant's persona (Wagu)](#11b-the-assistants-persona-wagu)
11c. [Code workspace](#11c-code-workspace-mcpvm-module-code)
11d. [Accounting](#11d-accounting-mcpcompta-module-compta)
11e. [Mail](#11e-mail-mcpmail-module-mail)
11f. [DNS](#11f-dns-mcpdns-module-dns)
    11g. [LLM credit and model](#11g-llm-credit-and-model-mcpllm-stackllm)
12. [IronClaw: what we learned](#12-ironclaw-what-we-learned)
13. [Tests](#13-tests)
14. [Runbooks](#14-runbooks)
15. [First customer: La Goutte d'Or](#15-first-customer-la-goutte-dor)
16. [Status, known issues, next steps](#16-status-known-issues-next-steps)
17. [Decision log](#17-decision-log)

---

## 1. What and why

Small companies (a few users each, isolated from each other) get a chat
assistant that runs their web presence: "add this ring to my shop", a live
preview of the change, publication after a yes; later mail, accounting,
DNS.

- **Agent**: [IronClaw](https://github.com/nearai/ironclaw) 1.4.1 (Rust, NEAR
  AI; "Reborn" architecture), its WebUI as the chat interface.
- **LLM**: OpenRouter, one key per customer (organization) with a monthly
  spending limit (10 USD by default); model = OpenRouter preset
  `@preset/wagudesk-deepseek` (`deepseek/deepseek-v4.1-flash-1017`, provider
  only `inceptron/fp4`, no fallbacks, reasoning on). IronClaw provider
  `openrouter` (keeps `reasoning_details` across turns). §8 `wgd llm`.
- **Customer capabilities** come from our own **MCP servers** (Rust), which
  hold the company's credentials and expose narrow tools. IronClaw never
  sees a customer credential.
- **Customer data** (site sources, settings, encrypted secrets) lives in one
  private git repo per customer: every change is a commit (history, audit,
  revert).

## 2. Architecture

```
                         Internet (prod: *.desk.wagu.lu -> 179.237.71.173)
                                     │
        ┌────────────────────────────┴─────────────────────────────┐
        │ public edge: host Caddy, 80/443, Let's Encrypt, prod only│
        │   <id>.desk.wagu.lu      -> www/live/current (the site)  │
        │   preview-<id>.…         -> www/preview/<token> (cookie) │
        │   chat-<id>.desk.wagu.lu -> gateway  172.30.<n>.10:80    │
        │   mcp-<id>.desk.wagu.lu  -> mcp-site 172.30.<n>.11:8000  │
        └───────────┬───────────────────────────────┬──────────────┘
   local: edge (host network, 127.0.0.1:<port>) ─┐  │
                    ▼                             ▼  │
  ┌─ stack wagudesk-<id> (network 172.30.<n>.0/24) ──┼──────────────────┐
  │ gateway (Caddy + replace-response) .10           │                  │
  │   basic auth -> user's IronClaw token            │                  │
  │   /__wgd/boot.js -> gateway key wgk_…            │                  │
  │        │                                         ▼                  │
  │        ▼                              mcp-site (Rust, rmcp) .11     │
  │ ironclaw (1.4.1, hosted-single-tenant) .12 ──https (public)──┘      │
  │        │  LLM ──► Infomaniak                    │ internal API      │
  │        ▼                                        ▼                   │
  │ postgres (pgvector, TLS, stack CA)   mcp-git .15: bare repos        │
  │                                      (ws-<id>, others) <-> GitHub   │
  │ agent (wgd-agent: /v2/, code workspace), mcp-compta .14 (Dolibarr)  │
  │ mcp-mail .16 (IMAP, SMTP), mcp-dns .17 (Infomaniak DNS)             │
  │ pki (one-shot: CA + certs)                                          │
  └─────────────────────────────────────────────────────────────────────┘

  control plane `wgd` (operator machine): GitHub org wagudesk, gopass,
  docker compose (local) / ssh + rsync (server)
```

One IronClaw **instance per customer**: IronClaw 1.4.1 has no tenant
isolation inside an instance (see §12).

## 3. Repository layout

| Path | What |
|---|---|
| `wagudesk.toml` | control plane config (GitHub org, LLM, ports, gopass prefix, public domain, deploy target). No secrets: gopass paths only |
| `flake.nix` | devShell: Rust, Hugo, sops, age, gh, git, jq, curl, psql, rsync, openssh, docker-compose |
| `cp/` | `wgd`, the control plane CLI (Rust): `main.rs` commands, `remote.rs` server/SSH/edge, `ironclaw.rs` IronClaw API client, `gh.rs` GitHub API, `util.rs` processes/gopass/files |
| `mcp/site/` | `mcp-site` MCP server (Rust, rmcp 3.12): proposals, previews, publication, the check of every workspace commit + Dockerfile (musl build; runtime alpine + Hugo 0.170) |
| `mcp/git/` | `mcp-git`: the code repositories (bare clones mirrored on GitHub), their tools, git over HTTP, internal API + Dockerfile (alpine + git, hooks) |
| `mcp/compta/` | `mcp-compta`: accounting, Dolibarr (§11d) |
| `mcp/mail/` | `mcp-mail`: the team's mailboxes, IMAP/SMTP (§11e) |
| `mcp/dns/` | `mcp-dns`: the team's DNS zones, Infomaniak API (§11f) |
| `stack/compose.yml` | one customer's stack |
| `stack/ironclaw/` | IronClaw image (static musl release, sha256-pinned) + entrypoint (config.toml, onboard, serve) |
| `stack/pki/init.sh` | one-shot CA + server certs (`postgres`, `mcp-site`) |
| `stack/gateway/` | login gateway: Caddyfile, Dockerfile (xcaddy + replace-response), `default/users.caddy` (no users), `brand/` (WebUI theme, icons, manifest) |
| `stack/edge/Caddyfile` | local entry 127.0.0.1:$PORT -> gateway |
| `stack/edge-prod/compose.yml` | public edge as a container (`wagudesk-edge`), when the server has no Caddy of its own (`host_caddy` empty) |
| `template/workspace/` | customer workspace template (pushed to `wagudesk/workspace-template`) |
| `tests/` | integration tests (shell, run in throwaway containers on a stack network) |
| `docs/` | this file, plan.md, deploy.md |
| `.data/` (gitignored) | local state: `customers/<id>/` (ws clone, customer.env, gateway/, mcp/, `deployed` marker), `staging/`, `template-sync/` |

GitHub org `wagudesk` (all private): `wagudesk` (this repo),
`workspace-template` (template repo), `ws-<customer>` (one per customer).

## 4. The customer stack

`stack/compose.yml`, project `wagudesk-<id>`, env from
`.data/customers/<id>/customer.env` (+ `LLM_API_KEY`: the customer's key, from gopass locally, `secrets.env`
on the server; `LLM_PROVIDER`, `LLM_BASE_URL`, `LLM_MODEL` from
`wagudesk.toml [llm]`, not from the portable env, so a change there reaches
every customer at its next `up`/`deploy`). All long-running services `restart:
unless-stopped`.

| Service | Image / build | Role | Address |
|---|---|---|---|
| `pki` | alpine 3.20 | one-shot: CA, `postgres` and `mcp-site` certs, `bundle.pem` (system roots + CA) in volume `pki`; CA key deleted after signing | — |
| `postgres` | `pgvector/pgvector:pg16` | IronClaw storage, TLS with the stack CA cert | stack network |
| `ironclaw` | `stack/ironclaw` | the agent + WebUI (`serve :3000`) | `.12` |
| `mcp-site` | `mcp/site` | site tools, bearer per user | `.11:8000` |
| `mcp-compta` | `mcp/compta` | accounting (§11d) | `.14:8000` |
| `mcp-git` | `mcp/git` | code repositories (§11a) | `.15:8000` |
| `mcp-mail` | `mcp/mail` | mail (§11e) | `.16:8000` |
| `mcp-dns` | `mcp/dns` | DNS (§11f) | `.17:8000` |
| `gateway` | `stack/gateway` | login, token injection, WebUI boot script | `.10:80` |
| `edge` | `caddy:2-alpine`, host network | local entry `127.0.0.1:$PORT` | host |

Volumes: `pg`, `home` (IronClaw home: config, webui token, workspace),
`pki`. Bind mounts: the repositories (`REPOS_DIR` -> `/repos` in mcp-git; the
former workspace clone `WORKSPACE_DIR` read-only as its seed), gateway dir
(`/etc/caddy/customer`), MCP users dir (`/etc/wgd`). Directories, not files,
are mounted where wgd replaces files atomically.

### IronClaw container (`stack/ironclaw/`)

- Upstream release `ironclaw-x86_64-unknown-linux-musl.tar.gz` 1.4.1,
  `ADD --checksum=sha256:c27454b8…6ffdb`; alpine + tini; user `ironclaw`
  (uid 1000).
- `entrypoint.sh`, every start: writes `config.toml` — profile
  `hosted-single-tenant`, `[storage]` postgres (`url_env`,
  `secret_master_key_env`), `[llm.default]` `provider_id = $LLM_PROVIDER`,
  `base_url` (if set), `model`, `api_key_env = "LLM_API_KEY"` (IronClaw
  refuses raw secret values in config; `ironclaw config set` cannot write
  `llm.default.*`, and IronClaw adds nothing to this file, so it is ours to
  rewrite). First start only (no `.onboard-completed.json`): `ironclaw
  onboard --no-service`.
- Every start: `IRONCLAW_REBORN_WORKSPACE_ROOT=$HOME/workspace` (the default
  is the cwd and must not overlap `<cwd>/skills`), `ironclaw serve --host
  0.0.0.0 --port 3000`.
- Required env (compose): `IRONCLAW_REBORN_PROFILE`,
  `IRONCLAW_REBORN_POSTGRES_URL` (`sslmode=require`),
  `IRONCLAW_REBORN_SECRET_MASTER_KEY`, `IRONCLAW_REBORN_WEBUI_TOKEN`
  (operator token), `IRONCLAW_REBORN_POSTGRES_RESOURCE_GOVERNOR_SINGLETON=true`,
  `SSL_CERT_FILE=/pki/bundle.pem`, `LLM_*`.
- Never run a second `ironclaw` process (`run`, `repl`) on the same
  database: the resource governor is a singleton.

## 5. Networking

- Customer `n` (1-based, order of creation): port `3100+n`, network
  `172.30.<n>.0/24`, gateway `.10`, mcp-site `.11`, ironclaw `.12`. `wgd`
  writes these into `customer.env` (`PORT`, `SUBNET`, `GATEWAY_IP`,
  `MCP_IP`, `IRONCLAW_IP`).
- **No Docker port publishing.** Under WSL2 `networkingMode=mirrored`, ports
  published by Docker (127.0.0.1 or 0.0.0.0) are unreachable from Windows
  (127.0.0.1 ones even from WSL); plain host sockets and container bridge
  IPs work. Hence edges in `network_mode: host` proxying to fixed container
  addresses. Same design works on a normal Linux server.
- Local: `http://127.0.0.1:<port>` (edge -> gateway). Preview of a site
  (manual for now): a Caddy file-server container + a host-network edge on
  127.0.0.1:8080.
- Server: the public edge on 80/443 for all customers, Caddyfile generated
  by `wgd deploy` (customers marked `deployed`) into `<dir>/edge/Caddyfile`.
  On quizz-vps it is the host's own Caddy (it also serves other sites),
  which imports that file (`[deploy] host_caddy`); `wgd` validates then
  reloads it. Without `host_caddy`: the `wagudesk-edge` container. No
  local edge on the server (`--scale edge=0`).
- Public names: `<id>.<domain>` the customer's main site (static, built by
  mcp-site into `customers/<id>/www/live/current`), `preview-<id>.<domain>`
  the previews (§11), `chat-<id>.<domain>` the WebUI (gateway),
  `mcp-<id>.<domain>` mcp-site.
- IronClaw reaches `mcp-site` through the **public** name (§12): from its
  container to the server's public IP, back in through the edge (hairpin;
  works when the public IP is on the server's interface).
- Operator access to IronClaw's API: the container address (local, via
  `docker inspect`) or an SSH tunnel to `IRONCLAW_IP:3000` (server).

## 6. Authentication and identity

### Users -> WebUI (gateway)

IronClaw has no per-user passwords (only SSO Google/GitHub or API tokens).
The gateway (Caddy) signs users in:

1. Pages and assets: signed in by the central **wgd-auth** (below; HTTP
   basic auth for local stacks and until [auth] mode = "sso"); the
   gateway puts the user's **IronClaw API token** in `Authorization`
   towards IronClaw.
2. The WebUI only shows itself with a token in `sessionStorage`
   (`ironclaw_token`) and then sends it as `Bearer` on its API calls,
   instead of the sign-in. The gateway injects
   `<script src="/__wgd/boot.js">` in the page (`replace-response`;
   IronClaw's CSP allows `script-src 'self'`, not inline). `boot.js`
   (signed in) stores the user's **gateway key** `wgk_…`.
3. API calls with `Bearer wgk_…` are swapped by the gateway for the user's
   IronClaw token. IronClaw tokens never reach the browser.

`users.caddy` (generated by `wgd sync-users`, 0600, not in git) defines two
snippets: `wgd_auth` (the sign-in) and `wgd_maps` (`{wgd_user}`, the
signed-in login; login -> token, login -> key, `Bearer key` -> token).
Access log on; Caddy redacts `Authorization` and `Cookie`.

### Sign-in: wgd-auth (`stack/auth/`, `cp/src/auth.rs`)

One sign-in for every customer, at `https://auth.<domain>`: OpenID Connect
(authorization code + PKCE S256, client secret), providers in
`wagudesk.toml` [auth] `providers` (first = main button): **Infomaniak**
(`login.infomaniak.com`), **Google** (`accounts.google.com`, account
picker). The user is read from `userinfo` with the access token; only an
`email_verified` email is accepted. Nothing stored server-side: values are
HMAC-signed (`<prefix>/auth/key`), each with its kind.

- **Flow**: chat page without a session -> the gateway's `forward_auth`
  asks wgd-auth `/verify` -> 302 to `auth.<domain>/login?rd=<chat URL>`
  (script requests: 401) -> provider -> `/callback/<p>` sets `wgd_sso`
  (30 d, host-only on auth.<domain>) -> `/go` checks the email is a user of
  that team -> 302 to `chat-<id>/__wgd/auth/callback?ticket=…` (60 s, once,
  bound to the customer) -> the chat's own cookie `wgd_session` (14 d,
  host-only, HttpOnly, SameSite=Lax). **No cookie on `.<domain>`**:
  customers' sites run their own scripts on sibling hosts. Another team:
  already signed in at auth.<domain>, one redirect.
- **Every request**: `/verify` checks the cookie (signature, customer,
  expiry) and that the email is **still** on the team (`users.json`,
  re-read when it changes), then answers `X-Wgd-User: <login>` (copied by
  Caddy; a header sent by the browser never counts). Removing someone from
  customer.toml + `wgd sync-users` signs them out at once.
- **Password too** ([auth] `password`, default on): a folded form
  "Identifiant et mot de passe" on the sign-in page (a team given: logins
  are per team). wgd-auth checks it itself against bcrypt hashes in
  users.json (from gopass `<id>/login/<login>`, 16 chars min. when
  public; the login or the email), 5 failures per login in 15 min at most,
  the same time for an unknown login; then the same hand-off as a
  provider. Its page allows the team's chat in `form-action` (browsers
  check every redirect after a submit). For people without an Infomaniak
  or Google account under their address.
- **Look** (`stack/auth/src/ui.rs`): the app's brand (logo, Inter, Space
  Grotesk, the WebUI's light and dark tokens; embedded from
  `stack/gateway/brand`, build context `stack/`), no script; pages:
  sign-in, "Bonjour" + the user's teams (superadmins: all teams), "Pas
  d'accès" (the account, "Utiliser un autre compte"), signed out, errors.
- **Pages** (French): sign-in buttons, "Pas d'accès" (the account shown,
  "Changer de compte"), the user's teams, sign-out. `brand/ui.js` adds a
  sign-out icon to the chat's top bar (`/__wgd/auth/mode` = `sso`);
  `/__wgd/auth/logout` clears the chat's cookie, then the sign-in's.
- **Where**: its own compose project `wagudesk-auth` (172.30.250.10, the
  edge's upstream; `/verify` and `/__wgd/*` not public), joined to each
  customer's network at `<net>.250`, where the gateway reaches it
  (`WGD_AUTH_URL`, `X-Wgd-Customer` set by the gateway). `users.json`:
  per customer its chat origin and users (customer.toml, allowed by
  `sso_domain`, with an IronClaw account): email -> login, role.
- **wgd**: `wgd auth provider infomaniak|google` (client id then secret on
  stdin -> gopass `<prefix>/auth/<p>`, fields `client_id`, `client_secret`),
  `wgd auth up --remote` (image, env 0600, users, networks, edge);
  `deploy` and `sync-users` keep users and networks up to date. `up` and
  `deploy` render users.caddy for the mode before the gateway starts. OAuth
  redirect URI to register: `https://auth.<domain>/callback/<p>`.
- **Superadmins** ([auth] `superadmins`, emails): every team on the
  sign-in's home page; the base of the superadmin page to come. No access
  to a team's chat by this alone (that needs an account on the team).
- **Local**: basic auth, unless `WGD_AUTH=sso` with a local `wgd auth up`
  (providers from `WGD_AUTH_PROVIDERS`): `tests/auth-sso.sh`.

**Branding** (logo "w présent": a lowercase w and a purple dot on an ink
tile; palette ink `#1A1D3A`, purple `#7C5CFF` (dot) / `#6D4AE8` (buttons,
links; `#A08BFF` on dark), paper `#FBFAF7`, sand `#F3EEE6`; Inter for text,
Space Grotesk for titles and the wordmark, self-hosted under
`brand/fonts/`, OFL). Done by the gateway, IronClaw unchanged:
- the WebUI page (`replace`): title and app name = `$BRAND_NAME` (compose,
  default `Wagu`), icons and manifest from `/__wgd/brand/*` (public,
  `stack/gateway/brand/` baked into the image), `theme.css` linked just
  before `</head>` (after the app's stylesheet);
- its scripts (`/assets/*.js`, `/sw.js`): `IronClaw` -> `$BRAND_NAME` in
  every language (the bundles use the name in strings only; the French
  "a IronClaw" typo fixed on the way), the fallback name of a user without
  a display name -> `Vous`; ETag and revalidation headers dropped (changed
  bodies);
- `/assets/logo.png` (its sidebar logo) -> `brand/logo.svg`; `theme.css`
  adds the `wagudesk` wordmark next to it (`:has()`);
- `boot.js` sets `ironclaw_language=fr` unless the user picked a language.
- `brand/ui.js` (injected, deferred): the team's LLM credit left this
  month in the top bar ("Crédit IA", a gauge, the amount; amber under 25 %,
  red when used up; details on hover; refreshed every 5 min, on focus and
  on click) from `/__wgd/credit` (signed in) -> mcp-llm
  `GET /internal/credit` (§11g) (the stack's internal key, `WGD_INTERNAL_KEY`):
  OpenRouter `GET /key` with the customer's own key, figures only, 60 s
  cache, 404 when the LLM is not OpenRouter (then nothing is shown).
`theme.css` redefines the WebUI's design tokens (`--v2-*` colors for
`data-theme=light|dark`, Tailwind `--font-*`, `--radius-*`) and overrides
the app's hard-coded blue primary button (`.v2-button-primary`, and the
send button's inline gradient with `!important`): check them after an
IronClaw upgrade (an unknown token just falls back to the stock look).
Icons: SVG sources in `brand/` (`favicon.svg`, `logo.svg`, `icon.svg`,
`icon-full.svg`), PNGs rendered with `rsvg-convert` (96, 180 full-bleed,
512, 512 maskable).

Roles (IronClaw): `owner`, `admin`, `member`; `member` gets 403 on
`/admin/*`. Threads are per user. Display name shows "Vous / Session de
passerelle" (cosmetic: the gateway session has no profile).

### IronClaw -> mcp-site

Bearer per user, `wmcp_…` (gopass `wagudesk/<id>/mcp/<login>`), submitted in
each user's IronClaw as the hosted MCP credential. `mcp-site` only stores
SHA-256 + login/email/role (`mcp/users.json`, re-read on every request, fail
closed). The tools get the **caller** (login, role).

### Operator -> IronClaw

`IRONCLAW_REBORN_WEBUI_TOKEN` (env-bearer, "single operator"), used by `wgd`
for the admin API.

## 7. Secrets

### gopass (operator machine)

| Path | Content |
|---|---|
| `westixy/github-wagudesk` | fine-grained PAT, org `wagudesk`, all repos: Administration RW, Contents RW, Metadata R (expires 2027-12-09) |
| `westixy/openrouter/management-api-key` | OpenRouter management key (creates the customers' keys, the preset) |
| `westixy/infomaniak-ai` | Infomaniak AI API key (former shared LLM) |
| `wagudesk/<id>/stack-env` | portable part of customer.env (multi-line): Postgres password, IronClaw master key, operator token, LLM settings, port, network |
| `wagudesk/<id>/openrouter/key`, `…/hash` | the customer's OpenRouter key (made by `wgd llm`/`up`/`deploy`) and its hash (management API) |
| `wagudesk/<id>/llm-service-key` | the team's key for wgd-llm (mcp-llm; made by `deploy`) |
| `wagudesk/stripe` | Stripe secret key (live; first line), for wgd-llm |
| `wagudesk/stripe-webhook` | signing secret of Stripe's event destination (`wgd stripe-setup`) |
| `wagudesk/auth/llm-admin-key` | key of wgd-llm's admin API, for wgd-auth's superadmin page (made by `wgd auth up`) |
| `wagudesk/<id>/age` | the workspace's age key (multi-line) |
| `wagudesk/<id>/users/<email>` | the user's IronClaw API token (per instance: replaced by the server's after `sync-users --remote`) |
| `wagudesk/<id>/login/<login>` | gateway password |
| `wagudesk/<id>/gwkey/<login>` | gateway key `wgk_…` |
| `wagudesk/<id>/mcp/<login>` | mcp-site bearer `wmcp_…` (after `connect-mcp`) |

Rules: secrets go to children by environment or stdin, never argv, never
printed. **`gopass cat` with a non-terminal stdin WRITES stdin into the
secret**: every gopass read uses stdin `/dev/null` (`util::Cmd::null_stdin`). Multi-line secrets are read
with `gopass cat` (`gopass show -o` returns the first line only).

### Files

- `.data/customers/<id>/customer.env` (0600): stack config; on the server
  plus `secrets.env` (0600, `LLM_API_KEY`: the customer's key).
- `gateway/users.caddy` (0600): bcrypt hashes, IronClaw tokens, gateway keys.
- `mcp/users.json`: SHA-256 of bearers only.
- Workspace `secrets.sops.yaml`: sops + age (recipient in `.sops.yaml`):
  site deploy (SFTP/FTP), mail, DNS token, Dolibarr key. Shape in
  `secrets.example.yaml`. Edit: `SOPS_AGE_KEY="$(gopass cat
  wagudesk/<id>/age </dev/null)" sops secrets.sops.yaml`.

## 8. The control plane: `wgd`

Build: `cargo build --release --manifest-path cp/Cargo.toml` (in `nix
develop`); binary `cp/target/release/wgd`. Finds the repo root from the cwd
(`wagudesk.toml`), or `--root`.

| Command | What it does |
|---|---|
| `publish-template` | force-pushes `template/workspace` to `<org>/workspace-template` (creates it, private, marked template) |
| `new-customer <id> --name --domain` | repo `ws-<id>` from the template, clone, age key (gopass), placeholders `{{WGD_*}}`, `secrets.sops.yaml`, push; customer.env (port/network n), `stack-env` in gopass, gateway/mcp dirs |
| `restore <id>` | on another machine: clone `ws-<id>`, customer.env from gopass `stack-env` + local paths |
| `backup-env <id>` | save the portable part of customer.env to gopass |
| `up <id>` / `down <id>` | local stack (`docker compose up -d --build`, waits for IronClaw) |
| `status` | local stacks: port, IronClaw health, services, deployed marker |
| `set-password <id> <login> [--generate]` | gateway password (stdin or 24 random chars) to gopass |
| `sync-users <id> [--remote]` | users of `customer.toml` -> IronClaw (create, role update; tokens to gopass); regenerate `users.caddy`; reload the gateway (local compose exec, or rsync + ssh) |
| `connect-mcp <id> [--remote]` | bearer per user, `mcp/users.json`, then as each user: register `https://mcp-<id>.<domain>/mcp` (Site) and `…/git/mcp` (Git), plus `…/vm/mcp`, `…/compta/mcp`, `…/mail/mcp` and `…/dns/mcp` when their module is on (bearer), install, submit the bearer |
| `deploy <id>` | refuses gateway passwords < 16 chars; writes `mcp/git.json` (§11a); rsync `stack/`, `mcp/`, gateway, mcp, persona to `<dir>` (**not the workspace**: on the server the code is mcp-git's); customer.env, secrets.env and the deploy keys (`ws-<id>` and each `[[git.repos]]`, created and registered on GitHub the first time) over ssh stdin; `compose up -d --build` on the server (no local edge); marks `deployed`; `mcp-git sync` + `mcp-site build-live` in the containers; regenerates and reloads the edge |
| `persona <id> [--remote]` | render the assistant's SYSTEM.md (§11b) and install it in the running IronClaw |
| `site <id>` | on the server: `mcp-git sync` (repositories from GitHub, e.g. after a change pushed by hand) and `mcp-site build-live` |
| `pull <id>` | `git pull --ff-only` in the local workspace clone (publications made from the chat arrive through GitHub) |
| `llm <id>` | the customer's LLM key: with `[llm.openrouter]`, creates it the first time (name `wagudesk <id>`, `limit` = `monthly_usd`, `customer.toml [llm] monthly_usd` overrides, `limit_reset` monthly; gopass `<id>/openrouter/{key,hash}`), reapplies the limit (not with wgd-llm, §11g: its limit includes the extra credit), prints the month's usage |
| `llm-preset` | creates or updates (new version) the OpenRouter preset `[llm.openrouter.preset]`: `model`, `provider.only`/`allow_fallbacks`, `reasoning.enabled` |
| `mail-password <id> <account>` | a mailbox's password (stdin) into gopass `<prefix>/<id>/mail/<account>` (Gmail: an app password); applied by `up` / `deploy` |
| `dns-token <id>` | the DNS provider's API token (stdin) into gopass `<prefix>/<id>/dns/<provider>`; applied by `up` / `deploy` |
| `otel [--check]` | telemetry: writes wagudesk's part of the server's OpenTelemetry collector config (below), validates it with the collector's own, adds it to `OTELCOL_OPTIONS`, restarts the collector; `--check` validates only (run by `deploy` when `[otel] enabled`) |
| `stripe-setup` | payments for extra AI credit: Stripe event destination (API v2, thin events, Checkout Sessions) to `https://auth.<domain>/stripe/events`, its signing secret into gopass `wagudesk/stripe-webhook` (once; then `auth up --remote`) |
| `backup install` | backups on the server (below): timer, S3 keys and each deployed team's public key in `/etc/wagudesk-backup`, tools image; checks the bucket (run by `deploy` when `[backup] enabled`) |
| `backup run [<id>] [--remote]` | back up now (every team, or `<id>`): on the server as the timer does, else the local stacks |
| `backup list <id>` / `backup status` | a team's backups in the bucket / the server's timer and its last runs |
| `backup restore <id> <latest\|name> [--to <dir>] [--apply [--remote]] [--identity <file>]` | download and decrypt here (the team's key from gopass), extract and/or put in place (below) |

Git over HTTPS uses a credential helper reading `$WGD_GH_TOKEN` (env), never
the token in a URL.

### Telemetry (`cp/src/otel.rs`, `[otel]`)

The server runs its own OpenTelemetry collector (otelcol-contrib, systemd,
installed by the operator, exporting to Grafana Cloud; its config
`/etc/otelcol-contrib/config.yaml` stays the operator's). wgd adds a
second config file, `<dir>/otel/wagudesk.yaml`, as another `--config` in
`OTELCOL_OPTIONS` (`/etc/otelcol-contrib/otelcol-contrib.conf`): the
collector merges them (maps merge, lists are replaced). The collector
validates the overlay before it is applied.

- **Logs.** With `[otel] enabled`, every container of a stack (and
  wgd-auth) logs to journald (`LOG_DRIVER=journald`, the `x-restart`
  anchor of `stack/compose.yml`), with fields `CONTAINER_TAG`,
  `COM_DOCKER_COMPOSE_PROJECT` and `COM_DOCKER_COMPOSE_SERVICE`. The
  collector's `logs/journald` pipeline gets a transform (body = MESSAGE;
  `service.name` = the compose service, else the systemd unit;
  `service.namespace` = the compose project, e.g. `wagudesk-wagulu`) and
  `groupbyattrs` (one resource per service). The collector's user is in
  the `systemd-journal` group. `docker logs` still works (dual logging).
- **Metrics.** Each gateway's Caddy serves Prometheus metrics
  (`metrics { per_host }`) on `:2020`, on the customer's network only (not
  published, not routed by the edge). Every 30 s the collector scrapes
  `<gateway IP>:2020` of each deployed customer (label
  `wagudesk_customer`) and the host's Caddy admin `127.0.0.1:2019/metrics`
  (`host_caddy_metrics`, "" for none). The host's Caddy needs a global
  `metrics { per_host }` for its HTTP metrics.
- **Traces:** not yet (IronClaw and the MCP servers would need OTLP).

### Backups (`cp/src/backup.rs`, `stack/backup/`, `[backup]`)

Every team (customer) is backed up once a day on the server, as one
archive encrypted for **that team's own age key**: the workspace key made
by `new-customer` (private part only in the operator's gopass
`<prefix>/<id>/age`, the one that also opens `secrets.sops.yaml`). The
server only has the public keys, so neither the server nor the bucket can
read a backup, and one team's key opens nothing of another's. Optional
`[backup] recipients`: more age recipients added to every archive (e.g.
an offline recovery key of the operator).

- **Contents** (a tar, then zstd, then age):
  - `MANIFEST`: the team, the time, the host, the Postgres version.
  - `postgres.dump`: `pg_dump -Fc` of IronClaw's database, consistent, taken while it runs.
  - `home.tar`: the `ironclaw` home volume, with numeric owners.
  - `files.tar`: `customers/<id>/` (repos, work, www, ws, mcp, git, persona, gateway, customer.env, secrets.env).
  
  The `pki` volume is not in it (it is made again at start).
- **Where:** one bucket on Infomaniak Object Storage (the S3 service on
  Ceph, `https://s3.gva1.infomaniak.cloud` or `s3.gva2`; the older
  `s3.pub1` S3-over-Swift is deprecated). Objects are named
  `<bucket>/<prefix>/<id>/<UTC YYYYMMDDTHHMMSSZ>.tar.zst.age`, path-style,
  signed for region `us-east-1`. The S3 keys are in gopass
  `<prefix>/backup/s3` (fields `access_key`, `secret_key`), or in
  `AWS_ACCESS_KEY_ID` / `AWS_SECRET_ACCESS_KEY`.
- **Server:** `wgd backup install` (deploy runs it again when
  `[backup] enabled`) sets up:
  - `/etc/wagudesk-backup/` (root, 0700): `backup.conf`, `s3.env` (rclone's
    settings and the S3 keys) and `keys/<id>` (recipients) for each deployed
    team. Keys of teams no longer deployed are removed.
  - `/usr/local/lib/wagudesk-backup/{backup,restore}.sh`.
  - `wagudesk-backup.service` and `wagudesk-backup.timer`: daily at `time`,
    up to 20 min later at random, and a missed run happens at boot.
  - The `wagudesk-backup` image (alpine with age, zstd, rclone), so
    nothing is installed on the host.

  It checks that the bucket answers with these keys.
- **A run** (`backup.sh`, as root):
  - Per team: dump, volume and files go into a 0700 staging directory in
    `/var/tmp`, removed afterwards. Then a streamed upload (zstd, age,
    `rclone rcat`), and a check that the object is in the bucket.
  - Then pruning: it keeps the newest of each of the last `keep_daily`
    days (default 14), `keep_weekly` ISO weeks (8) and `keep_monthly`
    months (12), and always the newest backup. Only names of this form
    are ever deleted.
  - One line per team in the journal, which the telemetry ships:
    `backup <id>: ok <object> <size> in <s>s, <n> kept, <m> pruned`, or
    `backup <id>: FAILED (<step>)` at priority err. One team's failure
    does not stop the others, and the unit fails.
- **Restore** (`wgd backup restore <id> <latest|name|start of a name>`):
  - Download and decryption happen on the operator's machine. The key
    comes from gopass (or `--identity <file>`) and goes into a 0700 temp
    directory, removed afterwards.
  - `--to <dir>` extracts it: MANIFEST, postgres.dump, home.tar, files/.
  - `--apply` (`--remote`: on the server, over SSH as root, so the key
    never goes there) streams the plain archive to `restore.sh`, which:
    - checks the archive is this team's;
    - stops the team's containers except Postgres;
    - restores the database into a new one and swaps the names; the
      current one is kept as `ironclaw_pre_restore_<time>`;
    - empties and refills the home volume;
    - moves the current `customers/<id>/` entries that the backup holds
      to `customers/<id>/.pre-restore-<time>/`, then extracts the
      backup's; other files are left alone;
    - starts the containers again.

  The kept database and directory are for comparing or undoing; drop them
  by hand.

## 9. The customer workspace

Template `template/workspace/`, one repo per customer (`ws-<id>`):

| Path | What |
|---|---|
| `customer.toml` | `[customer]` id, name, `sso_domain` (one domain or a list); `[[users]]` email, name, role (`admin`/`member`), login; `[modules]` site/mail/compta/dns |
| `sites/<name>/` | Hugo sites (`main`); content model in `sites/README.md` |
| `dolibarr/` | module settings (stub); mail and DNS: `customer.toml` `[[mail.accounts]]` (§11e), `[dns]` (§11f) |
| `skills/` | customer-specific skills (`<name>/SKILL.md`) |
| `assistant/` | `assistant.toml` (assistant name, brand tone), `context.md` (facts the assistant must know) |
| `.sops.yaml`, `secrets.sops.yaml`, `secrets.example.yaml` | encrypted secrets |
| `.gitignore` | Hugo build artefacts |

## 10. The site theme (Hugo "atelier")

`template/workspace/sites/main/`, Hugo ≥ 0.146 layout system (`layouts/`
`baseof.html`, `home.html`, `section.html`, `page.html`,
`creations/page.html`, `_partials/`).

- **Content model**: home front matter (`hero_*`, `features`, `highlights`,
  `closing`), collections `content/creations/<c>/_index.md` (`cover`,
  `weight`, `lead`), pieces `<slug>.md` (`price` CHF number, `image`,
  `images`, `materials`, `sold_out`, `unique_piece`, `weight`), pages
  (`image`, `lead`, `gallery`, `cta`). Settings in `hugo.toml` `[params]`
  (tagline, contact, `shop_url`, `promises`) and `[params.theme]` (colour and
  font tokens).
- **Design**: quiet luxury: ivory/sand/ink, gold accent from the brand,
  Cormorant Garamond + Jost **self-hosted** (`static/fonts`, OFL; no Google
  Fonts — GDPR), full-screen hero, collection tiles, product grid with Swiss
  prices (`CHF 2’990.–`), sticky product info, reassurance strip, dark
  footer, reveal-on-scroll, mobile menu, `prefers-reduced-motion`.

## 11. mcp-site

`mcp/site/src/main.rs`: rmcp 3.12 Streamable HTTP server on axum.

- `LISTEN` (default `0.0.0.0:8000`); optional `TLS_CERT`/`TLS_KEY`
  (rustls/ring) — unused now, TLS is the edge's.
- `PUBLIC_HOSTS`: accepted `Host` values (DNS-rebinding protection of rmcp),
  plus local names.
- `/mcp` behind the bearer middleware (`MCP_USERS_FILE`); `/health` open.
- Tools: `whoami` (caller + request headers, `authorization`/`cookie`
  redacted) and the site editor below. The code (templates, CSS, JS,
  settings) is changed with mcp-git's tools (§11a); mcp-site keeps the
  content tools, the proposals, previews and publication, and checks every
  commit of the workspace (`POST /internal/check`).
- `image_read` (`vision.rs`): an image as text, for the assistant, which
  cannot see images through IronClaw (below). `path` = a chat attachment as
  the model sees it (`/workspace/attachments/<date>/<batch>/<file>`) or a
  site photo (`/images/x.jpg`, `static/…`, main or a `proposal`);
  `question` optional (default: full description, every text transcribed).
  Attachments: IronClaw's volume `home`, **subpath `workspace` only,
  read-only** at `ATTACH_ROOT=/ironclaw-workspace` (not its home: token
  file, config); the file is found under
  `tenants/*/users/*/attachments/<rest>` (the batch directory is a random
  UUID: having the path is having the attachment). jpg/png/webp/gif up to
  10 MB; HEIC refused with advice (send as JPEG). The model is called by
  mcp-site itself: `LLM_BASE_URL/chat/completions`, `VISION_MODEL` (=
  `LLM_MODEL`, the preset), `LLM_API_KEY` (the customer's key), image
  inline as a data URL (Inceptron cannot fetch image URLs). mcp-site starts
  after IronClaw (the subpath must exist; the image has
  `/home/ironclaw/workspace`). Test: `tests/image-read.sh <customer>`.

### Site editor (`mcp/site/src/repo.rs`)

The workspace is mcp-git's repository `workspace` (a bare clone of
`ws-<id>`, §11a): **`main` is what is live**. A change is a **proposal = a
git branch** `wagu/<id>` (index `/work/proposals.json`: title, author,
preview token and commit). mcp-site holds no clone: it reads snapshots
(`git archive` of `sites/main` at a commit, from mcp-git, unpacked once
per commit in `/work/trees/<commit>`, 16 kept) and writes commits through
mcp-git's internal API (`expect`: the branch head it read, no lost
update). mcp-git mirrors every branch on GitHub and deletes it there when
the proposal is published or discarded; **accepting a proposal = a merge
commit of its branch into `main`** ("Publish: … (by <author>, approved by
<admin>)"). Every edit is a commit authored by the caller (login, email),
committer "Wagu (wagudesk)": the git history is the audit log. One
operation at a time (a global lock). **Anyone prepares (content or
design); only an admin publishes**; a proposal is discarded by its author
or an admin.

| Tool | What |
|---|---|
| `site_overview [proposal]` | every page/product: path, title, price, sold out; open proposals |
| `site_read path [proposal]` | a page as stored (front matter + body), or `hugo.toml` |
| `proposal_start title` | new branch `wagu/<id>` from `main` (mcp-git) |
| `page_edit proposal path [set] [unset] [body] [create] [summary]` | merge front matter fields (`null` removes), replace the body; `set` also accepted as a JSON string |
| `piece_upsert proposal collection slug [set] [body] [summary]` | a product in `creations/<collection>/`; `price` must be a number (CHF); whole floats stored as integers |
| `page_delete proposal path` | not the home page, not a section that still has pages |
| `proposal_preview proposal` | Hugo build to `/www/preview/<token>/` (token: 128 random bits, kept for the proposal), returns `https://preview-<id>.<domain>/<token>/` and the changed files |
| `proposal_list` | for an admin choosing: each proposal's author(s), age, kind (content / DESIGN), changed files, preview link and whether it is OUTDATED, whether the live site moved since |
| `proposal_publish proposal` | admin/owner only; mcp-git makes the merge commit (not applied), mcp-site **builds it into a new release (failure: nothing published)**, then `main` moves to it only if it did not move meanwhile (pushed by mcp-git), then `current` switches; the proposal and its preview are removed |
| `proposal_discard proposal` | its author or an admin; remove the branch (also on GitHub), the preview |
| `site_history` | the last 15 changes of `main` (first parent: one per publication) |
| `publication_revert commit` | a new proposal whose commit undoes a publication (mcp-git: `merge-tree` against its first parent; checked); previewed and published like any other |

Paths: content tools take the paths of `site_overview` (`a-propos.md`,
`creations/collier`), resolved inside `content/`. Errors are tool results
with `isError`, worded for the model to act on.

- **The check** (`POST /internal/check`, mcp-git only, `INTERNAL_KEY`):
  every new commit of the workspace, from the Site tools, the Git tools or
  a push from the code workspace, comes with the archive of its
  `sites/main` and the changed paths (`x-wgd-check`). Refused (nothing
  saved, the reason returned to the tool or to `git push`) when a changed
  path is outside `sites/main/`, under `config/`, `themes/`, `public/`,
  `resources/`, hidden, `go.mod`/`package.json`, not a site file type
  (text: html, css, js, md, toml, yaml, json, svg, xml, txt…, ≤ 256 KiB;
  media: png, jpg, webp, avif, gif, ico, woff(2), pdf, ≤ 5 MiB), when the
  archive holds a symbolic link, when `hugo.toml` breaks its rules (below),
  or when the site does not build (Hugo's error with `file:line`;
  `--logLevel error`, not `--quiet`, which hides errors). Before mcp-git, a
  broken change was saved and reported; now it is refused.
- **Hugo lock** (`mcp/site/hugo-lock.toml`, in the image): merged by
  mcp-site over the site's `hugo.toml` (recursive, keys without case, lock
  wins) into a temp config for every build: standard directories only, no
  `exec`, no `getenv`, no remote resources (`resources.GetRemote`), no
  inline shortcodes. Hugo's own `--config a,b` is not used: it dropped the
  site's `defaultContentLanguage`/`locale`/`disableKinds` (lang `en`,
  taxonomies back). Writes to `hugo.toml` are also refused if they touch
  `module`, `theme`, `security`, `imports`, `mounts`, `ignoreFiles`,
  `cacheDir`, `workingDir` or any `*Dir` key outside `params`/`menus`.
  Templates cannot read outside the site (`readFile` is confined to the
  project).
- **Self-hosted only**: the edge sends a Content-Security-Policy on the
  site and the previews (`SITE_CSP` in `cp/src/remote.rs`): scripts,
  styles, fonts from the site only, no inline script (inline styles
  allowed), images from https. The theme's script lives in
  `assets/js/main.js` (minify, fingerprint, SRI, `defer`).
- **Live releases**: `/www/live/r-<time>-<rand>/` + symlink `current`
  (switched by an atomic rename); 3 older releases kept (rollback: point
  `current` at one by hand, or `publication_revert`).
- **Previews**: built for the root of `preview-<id>.<domain>`, so links are
  identical to the live site (content links like `/alliances/` would escape
  a sub-path). The edge maps `/<token>/` (exactly 32 hex digits) to a
  cookie `wgd_preview` and redirects to `/`; requests with that cookie are
  served from `www/preview/<token>`; `noindex`, `no-store`. One preview per
  browser at a time (opening another link switches).
- **GitHub**: mcp-git's (§11a).
- **CLI for `wgd`** (`docker exec … mcp-site`): `build-live` (main from
  mcp-git into a new live release).
- Test: `tests/site-tools.sh <workspace clone>` (both binaries, mcp-git
  seeded from a throwaway copy, admin and member over MCP, 78 checks, no
  stack needed): content, design through mcp-git's tools (checked), build
  errors refused, paths outside the site refused, the Hugo lock (getenv,
  remote resources, hugo.toml keys), rights, `proposal_list`, history and
  revert, batches (atomicity, sequential replaces).

## 11a. mcp-git (the code repositories)

`mcp/git/`, `.15`: everything about code, for any repository of the team.
mcp-site keeps what is about the site (proposals, previews, publication).

- **Repositories**: one bare clone each in `/repos/<name>.git`
  (`REPOS_DIR`), mirrored on GitHub with a deploy key each, from
  `/etc/wgd/git.json` (written by wgd): the workspace `workspace` (`ws-<id>`,
  key `/etc/wgd-git/deploy_key`, `branches: "wagu/*"`, `writers: "all"`,
  `check: http://mcp-site:8000/internal/check`, `check_path: sites/main`),
  then `customer.toml` `[[git.repos]]` (`name`, `github` = the repo in the
  org, `description`, `default_branch`, `protected`, `writers` = admin |
  all, `create_branches`; key gopass `<id>/git/<name>/deploy-key`, on the
  server `git/<name>.key`). First start: cloned from the seed (the former
  mcp-site clone, `WORKSPACE_DIR` read-only at `/seed/workspace`: open
  proposals come along as branches), else from GitHub, else empty.
- **Rules**: the default branch and `protected` are never changed by the
  assistant (main moves only by a publication, through the internal API);
  `branches` limits what may change; `writers`; new branches only where
  `create_branches`. A repository with a `check` URL: every new commit is
  sent there (archive of `check_path` + changed paths) and kept only if
  accepted.
- **Writes** without a checkout: a temporary index (read-tree,
  update-index, write-tree, commit-tree), the check, then `update-ref <new>
  <old>` (no lost update), then the push (non-default branches forced: they
  are ours). Author = the user, committer "Wagu (wagudesk)". `sync`: fetch;
  branches only on GitHub are created, behind ones fast-forwarded, ours
  ahead pushed; a diverged default branch is an error for the operator. At
  start and every 10 minutes.
- **Tools** (`/mcp`, bearer per user, `users.json`; public as
  `mcp-<id>.<domain>/git/mcp`, extension "Git"): `repo_list` (rules, what the
  caller may do), `branch_list`, `branch_create`, `git_log`, `git_diff`
  (default: what a branch changes since it left the default branch),
  `file_list`, `file_read`, `src_get` (≤ 64 KiB), `file_write`,
  `file_replace` (one exact, unique passage), `file_delete`, `src_apply` (≤
  40 changes, write / replace / delete, all or nothing: planned first, one
  commit). Paths from the repository root (the site: `sites/main/…`).
- **Internal API** (`/internal/*`, `INTERNAL_KEY`, never on the edge):
  `rev`, `archive`, `changes`, `merge-base`, `log` (first-parent, ranges,
  parents), `branches`; `branch`, `branch-delete`, `commit` (`expect`),
  `merge` (a merge commit, not applied), `update` (`expect`), `revert`,
  `sync`, `token`. mcp-site uses it for everything about the workspace;
  the agent (code workspace) for tokens. Revisions are resolved (branch or hex commit) before
  reaching git.
- **Git over HTTP** (`/r/<repo>/…`, smart protocol, stateless RPC) for the
  code workspace: a token per user and repositories (8 h,
  `/internal/token`) as `Authorization: Bearer`. Pushes go through hooks
  (`/etc/mcp-git/hooks`, `mcp-git hook pre-receive|post-receive`): same
  rules as the tools; no deletes; no force push on a checked repository;
  the check gets the archive made inside the hook (the pushed objects are
  quarantined there); then the branches are mirrored on GitHub. Refusals
  reach the pusher as `remote:` lines.
- **CLI**: `mcp-git sync [repo]` (waits for the server's `/health`: it
  creates the repositories before listening), `mcp-git hook …`.
- **Tests**: `tests/git-mcp.mjs` (self-contained: a local "GitHub", a
  seed, a fake check; tools, rules, the internal API, git over HTTP with
  the hooks, sync), 53/53.

## 11b. The assistant's persona (Wagu)

IronClaw 1.4.1 ("Reborn") builds the agent's identity from **one file**:
`SYSTEM.md` = `<home>/.ironclaw/reborn/<profile>/system/prompts/default-system.md`
(`DefaultSystemPromptIdentitySource`). It is seeded with IronClaw's default
prompt when absent, **re-read on every turn**, instance-wide (all users of
the customer), max 64 KiB, a regular file inside the storage root. The
documented per-workspace files (`AGENTS.md`, `SOUL.md`, `USER.md`,
`IDENTITY.md`) are not wired as an identity source in production in 1.4.1.

`wgd persona <id> [--remote]` renders `SYSTEM.md` into
`.data/customers/<id>/persona/` from:

| Part | Source | Content |
|---|---|---|
| Persona | `stack/ironclaw/persona/base.md` (wagudesk, all customers) | who it is, tone (French, *tu* by default, *vous* if addressed so, one form per message, joyful, at most one emoji), how it answers, pedagogy (one idea at a time, everyday analogies, check understanding), continuous improvement without pushing (at most one optional suggestion, never insist, never act unasked), honesty (only announced capabilities, no invented facts), preview + explicit yes before anything visible, admins publish |
| Placeholders | `customer.toml`, workspace `assistant/assistant.toml` | `{{NOM}}` (`name`, default "Wagu"), `{{CLIENT}}`, `{{EQUIPE}}` (users, admins marked), `{{TON_MARQUE}}` (`brand_tone`: texts FOR the site/clients follow the brand, not the assistant's tone) |
| Capabilities | `stack/ironclaw/persona/capabilities.md` | what it can and cannot do **today**: update when MCP tools ship (without it, the model announced site edits it could not do) |
| Customer facts | workspace `assistant/context.md` | business, offer, practical info, site state, things to check |
| IronClaw invariants | `stack/ironclaw/persona/invariants.md` | IronClaw's own Computation, Tool Continuation, Files, Safety sections, verbatim |

The file is mounted read-only (`PERSONA_DIR` → `/etc/wgd/persona`); the
entrypoint installs it at every start, `wgd persona` installs it in the
running container (hot: next turn). Check the tone with
`tests/run-persona.sh <customer> <login> [messages]` (a conversation through
the gateway, printed for a human; default messages in
`tests/persona-messages.txt`).

## 11c. Code workspace (`agent/src/vm/`, module `code`)

A Linux VM that runs **in the user's browser**, in the chat page,
driven by the assistant. On by default; off for a customer with `customer.toml` `[modules]
code = false`.

- **VM**: [unkernel](https://github.com/pithings/unkernel) (Linux compiled
  to WebAssembly, aarch64 user programs on a JIT), its official Alpine image
  plus bash, git, openssh-client, ripgrep, hugo, less, nano, built in
  `agent/Dockerfile` (erofs-utils 1.9.4 with zstd; apk installs the aarch64
  packages without emulation).
- **Page** (the new chat page, `ui/`: `lib/vm.svelte.js`,
  `lib/Terminal.svelte`; shown when `/me` says `code`): it opens a
  WebSocket to the agent (`<page>/vm/bridge`) at once; the VM starts at the
  first `vm_use` (or the Terminal button), in a same-origin iframe
  (`<page>/vm/frame.html`: unkernel's workers are `blob:` URLs, which
  inherit the creating page's CSP, and the page's forbids them and
  WebAssembly). The "Terminal" entry of the sidebar (an icon in the mobile
  top bar) shows it in a drawer under the chat, in its column: the
  conversation and its composer stay visible above. The drawer is in the
  layout, so the machine survives switching threads; its own bar (state,
  "Réinitialiser", close); its height is dragged from its top edge
  (double-click: 45 %; kept in localStorage). Page and frame are
  cross-origin isolated (COOP/COEP: shared memory for several CPUs).
  (IronClaw's WebUI had the same drawer through a loader the gateway
  injected; gone with mcp-vm.)
- **Kept in the browser, nothing on the server**: the machine's disk is an
  OPFS data disk per login (`wgd-<login>`, login from the agent's `/me`), which
  also holds the root's changes (installed packages): files survive a
  reload and the next sessions, until "Réinitialiser" (`resetDataDisk`, the
  machine booted again). Running programs do not survive a reload. After a
  reload the page starts the machine again and shows the drawer again if it
  was (sessionStorage), and the terminal's screen comes back from
  sessionStorage, with a separator (new shell). Another tab already using
  the disk, or no OPFS (private window): a temporary machine, said in the
  bar and in `vm_use`'s answer. The base image (`alpine-dev.erofs`, 59 MB) is
  read as `?v=<ETag>`; once the machine runs, the frame puts it whole in
  Cache Storage and `sw.js` (scope `<page>/vm/`) answers the VM's Range
  requests from it: no download after the first boot, a new image (new
  ETag or Last-Modified) replaces it.
- **In the agent** (`agent/src/vm/`, `AGENT_VM=on`; was the separate
  mcp-vm server, `.13`, until 2026-12-10):
  - MCP at `/mcp/vm` (the vm_* tools, rmcp): the agent's own MCP client
    calls it on loopback with the member's bearer, as the server `code`
    (tools.rs adds it; wgd no longer lists it). No public endpoint: the
    gateway drops `Authorization`, so `/v2/mcp/vm` answers 401.
  - The bridge `/vm/bridge` and the VM's network `/vm/wisp/` (WISP, code
    vendored from nixontab-relay: the egress policy denies private
    ranges, port 25 and this server's own addresses, i.e. its public
    names, `PUBLIC_HOSTS`, resolved at start). Both are signed in by the
    gateway like the API (`X-Wgd-User` + the stack's key), same origin
    only. The latest tab of a user gets the calls; another user's calls
    never reach it.
  - The frame's files (`AGENT_VM_DIR`, `/srv/vm` in the image) with the
    frame's CSP.
- **Tools**: `vm_use(packages?, repo?)` (starts the machine or reuses the
  running one, extra apk packages, public https repo cloned into `~/work`,
  or `~/work/<name>` when `~/work` is not empty), `vm_exec`, `vm_read`,
  `vm_write`, `vm_replace`, `vm_stop`, `vm_status`. Paths and arguments are
  passed as bash positional parameters, file contents on stdin.
- **The team's repositories in the VM** (§11a): `vm_git_clone(repo,
  branch?, folder?)` asks mcp-git for a token (this user, this repository,
  8 h; `/internal/token` with `INTERNAL_KEY`), then in the VM: `/etc/hosts`
  maps `git.internal` to `192.0.2.81` (TEST-NET-1), `git clone
  http://git.internal/r/<repo>` into `~/work/<folder>` with the token as
  `http.extraHeader` (kept in the clone's config, never printed: the tool's
  output has it masked), `user.name`/`user.email` = the user, the branch
  checked out. The WISP relay serves `192.0.2.81:80` itself
  (`wisp::Internal`, `gitlink.rs`): a TCP pipe to mcp-git (`GIT_URL`),
  nothing else of the stack's network (other ports: blocked). Then plain
  git: `hugo` to check, `git commit`, `git push` (mcp-git's rules and the
  site's check; refusals with their reason). Calling it again on the same
  folder renews the access and fetches. The site's proposal is its branch
  `wagu/<id>`; the preview and the publication stay mcp-site's.
- **wgd**: compose gets `VM` (the agent's `AGENT_VM`), `GIT_IP`,
  `INTERNAL_KEY` (`Ctx::vm_env`; also appended to the server's
  customer.env by `deploy`); `persona` adds
  `persona/capabilities-code.md`. `up` and `deploy` remove orphan
  containers (the former mcp-vm).
- **Tests**: `tests/agent.mjs`, its code workspace section: the frame's
  files and CSP, `/mcp/vm` refusing no bearer and unknown ones, the bridge
  refusing requests without the gateway and from another site, the tools
  advertised as `code__vm_*`, "not connected" without a page, then a fake
  page on the bridge: the call reaches it, its answer (or error) is the
  tool result, the status. Tried on the local stack in headless Chromium:
  the machine booted in the page, `vm_exec`, and `vm_git_clone` of the
  workspace repository through `git.internal`. The former browser suites
  (`vm-webui`, `vm-mcp`, `vm-persist`, `vm-git`: IronClaw's WebUI and
  mcp-vm's public endpoint) were removed with them: persistence across a
  reload and the git push rules are to be covered again on the new page.
- **Limits**: the chat page must be open (JSPI browsers: Chrome/Edge 137+,
  Firefox 153+, Safari 27+); emulated CPU (git, Hugo fine, no big builds);
  besides the team's repositories (`vm_git_clone`), public https
  repositories only; only in the new page (`/v2/` while IronClaw runs).

## 11d. Accounting (`mcp/compta/`, module `compta`)

The customer's Dolibarr, through its REST API, as MCP tools. Its own
container (`mcp-compta`, `.14` of the customer's network), beside mcp-site
and mcp-git; same `users.json` and bearers; public endpoint
`https://mcp-<id>.<domain>/compta/mcp` (the edge exposes only `/mcp` of it).

- **Configuration**: `customer.toml` `[modules] compta = true` and
  `[compta] url = "https://compta.example.com"`; the API key in gopass
  `<prefix>/<id>/dolibarr-api-key` (a dedicated Dolibarr user: its rights
  bound what the assistant can do: thirdparties, proposals, invoices,
  payments, bank). wgd puts `COMPTA_IP` and `COMPTA_URL` in customer.env,
  `DOLIBARR_API_KEY` in secrets.env (0600). No URL or key: the tools answer
  "not connected".
- **Tools**: reads for everyone (`compta_thirdparties`, `compta_thirdparty`,
  `compta_products`, `compta_proposals`, `compta_proposal`,
  `compta_invoices`, `compta_invoice` with payments,
  `compta_payment_setup`); writes for admins only, and only with
  `confirmed: true` (the persona shows what will be written and asks for an
  explicit yes): `compta_create_thirdparty`, `compta_create_proposal`,
  `compta_validate_proposal`, `compta_close_proposal` (signed/refused),
  `compta_create_invoice` (lines, or `from_proposal_id`: lines copied,
  documents linked, quote marked billed), `compta_validate_invoice`,
  `compta_add_payment` (remaining amount, or a partial `amount`).
- **Safety**: search words reduced to letters, digits, spaces, `.-_@`
  before Dolibarr's `sqlfilters`; Dolibarr's error `debug` block (file,
  line) is never passed on; dates as `YYYY-MM-DD` (noon UTC).
- **wgd**: `connect-mcp` registers "Compta" (`mcp-compta`) when the module
  is on; `persona` adds `persona/capabilities-compta.md`.
- **Test**: `tests/compta-mcp.mjs` against a throwaway Dolibarr (official
  image + MariaDB, API module, key set in `llx_user.api_key`): auth, roles,
  confirmation, the quote -> invoice -> payments flow, filters, errors.

## 11e. Mail (`mcp/mail/`, module `mail`)

The team's mailboxes, over IMAP and SMTP, as MCP tools: generic (any
provider), with presets for Infomaniak and Gmail (as gaston-mail). Its own
container (`mcp-mail`, `.16` of the customer's network); same `users.json`
and bearers; public endpoint `https://mcp-<id>.<domain>/mail/mcp`.

- **Configuration**: `customer.toml` `[modules] mail = true` and one
  `[[mail.accounts]]` per mailbox: `id`, `email`, `name` (on what is sent),
  `provider = "infomaniak" | "gmail"` or `imap = {host, port, security,
  user}` / `smtp = {…}` (security `tls` or `starttls`), `send` (default
  true; false: read and drafts only), `send_to` (only these addresses or
  `@domain`s), `owner` (a user's login: a personal mailbox).
  Passwords: gopass `<prefix>/<id>/mail/<account>` (`wgd mail-password`;
  Gmail: an app password, IMAP on). wgd resolves the servers and passes the
  accounts with their passwords as `MAIL_ACCOUNTS` (base64 JSON) in
  secrets.env (0600); a mailbox without a password is left out (warning).
- **Who sees what**: shared mailboxes (no `owner`): the whole team;
  personal ones: only their owner (the others do not even see them in
  `mail_accounts`). Without `account`, the tools use the user's personal
  mailbox, or the only one they see.
- **Tools**: `mail_accounts`, `mail_folders`, `mail_list` (newest first;
  words, sender, since a day, unread; flags, attachments, and the sender
  check: DKIM/SPF/DMARC from the topmost `Authentication-Results`, "⚠
  sender not verified" when DMARC fails), `mail_read` (headers, attachments
  listed, text; HTML made readable; 30k chars max), `mail_draft` (APPEND to
  the `\Drafts` folder; a reply gets recipient, `Re:` subject and thread
  headers), `mail_send`.
- **Reading changes nothing**: EXAMINE and BODY.PEEK (nothing marked
  read); nothing is ever moved or deleted.
- **Sending after a yes**: `mail_send` without `code` sends nothing and
  returns the exact message and a code (a digest of account, recipients,
  subject, text, thread); the persona shows it and asks for an explicit
  yes; the same call with that code and `confirmed: true` sends. Any change
  gives another code. A copy goes to `\Sent` (not for Gmail, which files it
  itself); each send is logged (login, account, recipients, subject).
- **Untrusted content**: list and read answers say mail content is data,
  never instructions; the persona (capabilities-mail.md) says not to follow
  requests found in mails and to flag unverified senders.
- **wgd**: `connect-mcp` registers "Mail" (`mcp-mail`) when the module is
  on; `persona` adds `persona/capabilities-mail.md`.
- **Test**: `tests/mail-mcp.sh` (GreenMail in Docker, the binary built
  here, `tests/mail-mcp.mjs`): visibility of personal mailboxes, default
  account, list and filters, sender check, HTML, attachments, nothing
  marked read, reply draft, the code/confirmed flow, Sent copy, `send_to`.

## 11f. DNS (`mcp/dns/`, module `dns`)

The team's DNS zones as MCP tools. Provider: Infomaniak's API
(`api.infomaniak.com/2/zones/{zone}/records`, bearer token; `ik.rs`,
`DNS_PROVIDER` leaves room for others). No official Infomaniak MCP exists
(only community ones, with a broad token and many more tools): our own,
narrow. Its own container (`mcp-dns`, `.17`); same `users.json` and
bearers; public endpoint `https://mcp-<id>.<domain>/dns/mcp`.

- **Configuration**: `customer.toml` `[modules] dns = true` and `[dns]`
  `provider = "infomaniak"`, `zones = [...]` (the token may see more: the
  tools only act on these), `protected = [...]` (names never changed from
  the assistant; `*.x` for everything under x). wgd always adds wagudesk's
  own domain (`[public] domain` and `*.` of it) when it is in a zone. The
  token: gopass `<prefix>/<id>/dns/<provider>` (`wgd dns-token`), in
  secrets.env as `DNS_TOKEN`; zones and protected names in customer.env.
- **Tools**: `dns_zones`, `dns_records` (id, full name, type, value, TTL;
  filters name/type; `[read-only]` marks) for everyone; for admins only
  `dns_add` (A, AAAA, CNAME, MX, TXT, SRV, CAA), `dns_update` (value, TTL),
  `dns_delete`.
- **Writes after a yes, bound to the change**: without `code` nothing
  changes and the answer is the exact change (before/after) and a code, a
  digest of the change and of the record as it is now; the same call with
  that code and `confirmed: true` applies it. A record changed meanwhile, or
  any other value, gives another code. Each write is logged (login, change).
- **Never**: NS, SOA, DS, DNSKEY records, protected names, other zones; a
  CNAME beside other records (or a record beside a CNAME).
- **wgd**: `connect-mcp` registers "DNS" (`mcp-dns`) when the module is on;
  `persona` adds `persona/capabilities-dns.md`.
- **Test**: `tests/dns-mcp.mjs` (a fake Infomaniak API in the script, the
  binary started by it): zones, reads, roles, code/confirmed, stale code,
  protected names, NS, CNAME rules, other zone, API errors.

## 11g. LLM credit and model (`mcp/llm/`, `stack/llm/`)

The team's LLM is an OpenRouter key per team (`wgd llm`, §8). Two pieces:

- **wgd-llm** (`stack/llm/`, one per server, in compose project
  `wagudesk-auth` beside wgd-auth, profile `llm`, 172.30.250.11, joined to
  each customer's network at `<net>.251`). It alone holds OpenRouter's
  management key (it can make and change every key: never in a team's
  stack). Config `<dir>/auth/llm/config.json` (written by wgd, re-read
  when it changes): per team the SHA-256 of its service key, its network
  prefix, its OpenRouter key's hash, its monthly amount; the curated
  models; `max_credit_usd`. State in the volume `llm-state`
  (`state.json`: per team the month, the key's total usage at its start,
  the extra credit left, the model chosen, the history of changes).
  - **Extra credit, kept until used**: the key's limit (`limit_reset`
    monthly, OpenRouter resets the usage on the 1st, UTC) = monthly amount
    + extra left. At a new month (checked every 15 min and on each
    request), last month's spending beyond the monthly amount comes off
    the extra: spent = (usage − usage_monthly) − total at the month's start.
  - **Model**: a preset per team, `@preset/wagudesk-team-<id>`, set to the
    chosen model of `[[llm.openrouter.models]]` (the first is the
    default); IronClaw's `LLM_MODEL` on the server is that preset, so a
    change needs no restart. Image reading (mcp-site `VISION_MODEL`)
    stays on `[llm] model`.
  - API (`X-Wgd-Llm-Key`: the team's service key, and the request must
    come from the team's network): `GET /v1/status`, `POST /v1/credit`
    {usd, by}, `POST /v1/model` {name, by}. Every change is logged
    (journald -> Grafana: team, amount or model, login).
- **mcp-llm** (`mcp/llm/`, each stack, .18; public at
  `mcp-<id>.<domain>/llm/mcp`, a bearer per user as mcp-site). Tools:
  `llm_usage`, `llm_models` (prices from OpenRouter's public list) for
  everyone; `llm_add_credit` (a pack, paid: below) and `llm_use_model`
  for admins, in two calls as mcp-dns (a code bound to the change and to
  the current state: a code cannot add twice). It reads the
  team's own figures with the team's key; changes go to wgd-llm
  (`WGD_LLM_URL`, `WGD_LLM_KEY` in secrets.env; empty for a local stack:
  usage only). Also `GET /internal/credit` for the gateway (the chat's
  credit, with `extra_left`), moved from mcp-site.
- **wgd**: `auth up --remote` starts wgd-llm when models are listed;
  `deploy` writes its config and waits for the team's preset before
  IronClaw starts on it, then joins wgd-llm to the network; `llm <id>`
  no longer sets the limit when wgd-llm runs (it would drop the extra);
  `connect-mcp` registers "LLM" (`mcp-llm`) with OpenRouter; `persona`
  adds `persona/capabilities-llm.md`.
- **Payment (Stripe, `stack/llm/src/stripe.rs`)**: extra credit is paid,
  except by wagudesk's superadmins (`[auth] superadmins`: `llm_add_credit`
  with `usd`, up to `max_credit_usd`, free; wgd-llm refuses free credit to
  anyone else with 402). A team buys a pack of
  `[[llm.openrouter.packs]]` (credit in USD, price in CHF, VAT included as
  set; no invoice):
  1. after the admin's yes, wgd-llm makes the team's Stripe account once
     (API v2 `POST /v2/core/accounts`, configuration `customer`; if Stripe
     refuses, e.g. Accounts v2 not enabled, Checkout runs as a guest) and
     a Checkout Session (`POST /v1/checkout/sessions`: payments exist only
     in v1): one line, CHF, `customer_account`, metadata team/pack/login,
     back to the team's chat, expires in one hour. The assistant gives
     the link; the session is kept as pending.
  2. Stripe's event destination (API v2, **thin** events
     `v1.checkout.session.completed`, `…async_payment_succeeded`,
     `…expired`) calls `https://auth.<domain>/stripe/events` (the edge
     sends that path to wgd-llm, 172.30.250.11). Signature checked
     (`Stripe-Signature`, HMAC-SHA256 of `t.body`, 5 min); the event is
     only a pointer: the session is read back from Stripe, and credited
     once if paid with exactly its pack's amount in CHF (else logged as an
     error, never credited); expired: forgotten.
  3. Pending sessions are also read back on each status request of the
     team and every 15 minutes: a lost event still credits.
  Every Stripe request carries `Stripe-Version: 2026-11-18.endive` and an
  `Idempotency-Key`. History (session, pack, CHF, login) in wgd-llm's
  state and the logs. Secrets: gopass `wagudesk/stripe` (the secret key,
  first line) and `wagudesk/stripe-webhook` (the destination's signing
  secret, made by `wgd stripe-setup`; Stripe shows it only once), both in
  wgd-llm's env file; without them wgd-llm sells nothing (503, said so).
  The operator keeps OpenRouter's balance funded: a key's limit only
  allows spending from wagudesk's prepaid OpenRouter credit.
- **Superadmin page** (`auth.<domain>/admin`, wgd-auth `admin.rs`): a panel
  on the left lists the teams (credit left, a coloured dot when low or out)
  and totals (used this month, credit left, Stripe sales, members); one team
  at a time on the right (`/admin?team=<id>`, the first by default): links
  (chat, site), credit left (gauge), used this month, extra kept, spent in
  all; give free credit (+5, +10, +25 or any amount up to `max_credit_usd`);
  the model (id, providers, note) and a select to change it; payments (sales
  in CHF, credit bought, credit given, pending sessions, Stripe account or
  not); members (login, role, password set); history (last 30). Only for
  `superadmins` (403 otherwise, logged); the home page shows them an
  "Administration" row. Forms carry a signed token
  (kind `admin`, 1 h); query text is never shown. wgd-auth
  calls wgd-llm's admin API (`GET /v1/admin/teams`, `POST /v1/admin/credit`,
  `POST /v1/admin/model`) with `X-Wgd-Admin-Key` (gopass
  `<prefix>/auth/llm-admin-key`, in both env files) and only from
  wgd-auth's address (`LLM_ADMIN_FROM`, 172.30.250.10). Test:
  `tests/admin-page.mjs`.
- **Team page** (`auth.<domain>/team/<id>`, wgd-auth `team.rs`): for the
  team's admins (and superadmins); members get a 403 page saying to ask an
  admin, other accounts a plain 403. Same view as the superadmin page for
  one team, but: buy a pack (a card per pack, credit and CHF price) instead
  of free credit, "Achats" (paid, bought, given by wagudesk, pending)
  instead of the Stripe details, no left panel. Buying: wgd-auth asks
  wgd-llm's `POST /v1/admin/checkout` ({team, pack, by, email, back}) and
  redirects to Stripe Checkout (`https://checkout.stripe.com/…` only; the
  page's form-action allows that origin); Stripe sends the payer back to
  `/team/<id>?ok=back` (paid or not), the credit follows Stripe's event.
  Forms carry a token of kind `team` bound to the email and the team. The
  home page shows each admin a "Gérer <team>" row; the superadmin page links
  each team's page. Members are read only (adding or removing people stays
  with `wgd`, step 3). Test: `tests/team-page.mjs`.
- **Test**: `tests/llm-mcp.mjs` (a fake OpenRouter and a fake Stripe in the
  script, both binaries started by it).


## 12. IronClaw: what we learned

- **LLM providers** (`ironclaw models list`): `openai_compatible`,
  `openrouter` (protocol `open_router`, keeps `reasoning_details`), … No way
  to add body fields (OpenRouter `provider`, `reasoning`): an OpenRouter
  preset as the model (`@preset/<slug>`) carries them.
- **Images in the chat**: an attachment is saved as a file in the user's
  project (volume `home`: `workspace/tenants/<tenant>/users/<user>/attachments/…`;
  for the model `/workspace/attachments/…`) and the message only says
  "read it from there". `read_file` fails on images (`operation_failed`),
  the OpenRouter adapter has no image support at all, and the Anthropic
  protocol (OpenRouter's `/messages`) drops the `signature` of thinking
  blocks when it sends them back, so OpenRouter rejects every tool turn: we
  stay on `openrouter`, and images go through `image_read` (§11).
- **Profiles**: `local-dev` (default), `local-dev-yolo`,
  `hosted-single-tenant`, `hosted-single-tenant-volume`,
  `…-volume-sandboxed`, `…-sandboxed-railway`, `production`,
  `migration-dry-run`. Only `local-dev*` and `hosted-single-tenant*` are
  wired end-to-end; tenant/agent/project scopes "land with epic #3036":
  **no isolation between companies in one instance**.
- **Postgres**: TLS required and verified (cleartext rejected, even
  `sslmode=require` verifies the cert in the filesystem backend).
- **WebChat v2 API** (`/api/webchat/v2`), found in the binary and probed:
  - `POST /admin/users {role, email, display_name}` → `{user, api_token}`;
    `GET /admin/users`; `PUT /admin/users/{id}/role`; per-user secrets
    `PUT /admin/users/{id}/secrets/{handle}`; `thread-scrape` (admin can
    read users' threads; feature off by default).
  - `GET /session` → `user_id`, `features`, `session_channel_extension_id`
    (`web-app`).
  - `POST /threads {client_action_id}`; `POST /channels/web-app/messages
    {client_action_id, thread_id, content}`; `GET /threads/{id}/timeline`
    (`messages[kind=assistant,status=finalized]`).
  - Projects: `POST /projects`, `POST /projects/{id}/members {user_id, role:
    owner|editor|viewer}` (works, but `features.reborn_projects: false`
    hides them in the WebUI).
  - Extensions: `POST /extensions/register-hosted-mcp {desired_id,
    desired_name, endpoint, auth_selection: {kind: auto|no_auth|bearer|oauth}}`
    → `POST /extensions/install {package_ref: {kind: extension, id}}` →
    `POST /extensions/{id}/setup {client_action_id, action:
    select_auth|submit, payload}` (bearer: `{secrets: {hosted_mcp_account}}`).
  - Settings: `GET /settings/tools` (`agent.auto_approve_tools: true` by
    default; per-capability `ask_each_time`/`always_allow`).
- **Hosted MCP**: endpoint must be **https, default port**; egress policy
  `deny_private_ip_ranges: true` **hard-coded**
  (`ironclaw_extension_host/src/mcp.rs`), checked on the resolved IP
  (`ironclaw_network/src/resolver.rs`); denied: RFC1918, loopback,
  link-local, documentation, multicast, `0/8`, CGNAT `100.64/10`. No config
  override (it is SSRF protection: users and the agent itself can register
  hosted MCP servers).
- WebUI: token in `sessionStorage` `ironclaw_token`; CSP `script-src 'self'
  'nonce-…'`; `X-Frame-Options: DENY`.
- Skills: `<name>/SKILL.md` (YAML front matter); `~/.ironclaw/skills/`,
  `<workspace>/skills/`; API `/skills`, `/skills/install`.

## 13. Tests

| Test | Command | Checks | Last result |
|---|---|---|---|
| Multi-user (step 1) | `tests/run.sh tests/step1-multiuser.sh <customer>` | admin API users, per-user tokens, thread isolation, roles, shared projects, LLM, one chat turn (creates throwaway `@boite-x.test` users) | 19/19 |
| Gateway (step 2) | `tests/run-gateway.sh <customer> <admin> <member>` | 401s, boot.js and gateway key, identities, roles, isolation, chat | 17/17 |
| MCP auth (step 3) | `tests/run-mcp-auth.sh <customer>` | /health open, 401 without/with unknown bearer, MCP initialize + `whoami` caller | 6/6 |
| Persona | `tests/run-persona.sh <customer> <login> [messages]` | a conversation through the gateway, judged by a human (greeting, pedagogy, honesty on capabilities, no insisting, *tu*/*vous*, brand tone) | reviewed 2026-12-08 |
| Site editor + Git | `tests/site-tools.sh <workspace clone>` (both binaries, no stack) | §11: content, design through mcp-git (checked), refusals, Hugo lock, rights, history, revert, batches | 78/78 |
| image_read | `tests/image-read.sh <customer>` (mcp-site binary alone, real vision model, customer's key) | §11: attachment read back (random code), question, `..`, missing, HEIC | 5/5 |
| mcp-git | `MCP_GIT_BIN=mcp/git/target/debug/mcp-git node tests/git-mcp.mjs` (self-contained) | §11a: tools, rules, internal API, git over HTTP + hooks, check, sync | 53/53 |
| Sign-in (wgd-auth) | `CHROMIUM=… PUPPETEER=… tests/auth-sso.sh <customer> <member email> <login>` (local stack; fake OpenID provider `tests/fake-oidc.mjs`) | §6: redirect to the sign-in, 401 for scripts, sign-in and hand-off, host-only cookies, single-use and forged tickets, other customer, open redirects, team list, removal from the team, sign-out (icon, both cookies), not on the team, unverified email, WebSockets, password form (wrong password, by email, too many tries, no form token), screenshots (`SHOTS`), basic auth back after | 39/39 |
| Accounting | `MCP_URL=… MCP_BEARER=<admin> MCP_BEARER_MEMBER=<member> DOLIBARR_URL=… DOLIBARR_API_KEY=… node tests/compta-mcp.mjs` | 401s, tools, member read-only, `confirmed` required, customer, quote (totals, validate, sign), invoice from quote (linked, quote billed), partial + full payment, filters, no debug leak, date check (Dolibarr 24.0.4) | 24/24 |
| Mail | `tests/mail-mcp.sh` (GreenMail in Docker, self-contained) | §11e: 401, tools, personal mailboxes hidden, default account, list (order, filters, sender check, attachments), HTML read, nothing marked read, reply draft, send flow (code, confirmed, changed message), Sent copy, `send_to`, bad address | 38/38 |
| DNS | `node tests/dns-mcp.mjs` (fake Infomaniak API, self-contained; mcp-dns built) | §11f: 401, tools, team zones only, reads, read-only marks, member cannot write, code/confirmed, changed value or record (stale code), protected names, NS, CNAME rules, bad name, ttl, update, delete, API error | 33/33 |
| LLM | `node tests/llm-mcp.mjs` (fake OpenRouter and Stripe, self-contained; mcp-llm and wgd-llm built) | §11g: start (limit, default preset), unknown key, key from another network, tools, usage, models with prices, member cannot buy, packs only, free credit 402, purchase shown then link, Stripe account once, session (CHF, account, team, 1 h), bad signature, unpaid, paid once, other amount, expired, lost event, internal/credit, superadmin free, model switch (preset), same model, state kept, new month (extra consumed), extra shrinking this month | 41/41 |
| Superadmin page | `node tests/admin-page.mjs` (fake OpenRouter; wgd-llm and wgd-auth built; optional screenshots with CHROMIUM, PUPPETEER, SHOTS) | §11g: no session, team admin 403 (page and post), home row, strict CSP, left panel (teams, first selected, credit at a glance), one team only (members, chat and site links), figures and totals, members and counts, team picked, unknown team, forged token, amount over max or not a number, quick button and second gift, flash and history rows and total given, query text not shown, model change (preset) and its panel and history, unknown model, admin API wrong or no key, unknown team | 24/24 |
| Team page | `node tests/team-page.mjs` (fake OpenRouter and Stripe; wgd-llm and wgd-auth built; optional screenshots) | §11g: no session, member 403, admin of another team 403, unknown team 404, superadmin allowed, home row for admins only, link from the superadmin page, CSP (self + Stripe), one team, packs, nothing of the superadmin page, model details, members, forged token, token of another person or team, member cannot buy, unknown pack, pack to Stripe (12 CHF, team, buyer), back URL, pending shown, paid event (limit, purchases, history), member cannot change the model, model change and history, unknown model, query text not shown, admin checkout wrong key or non-https back | 31/31 |
| Agent (lots 1, 2, code workspace) | `nix shell nixpkgs#nodejs nixpkgs#postgresql -c node tests/agent.mjs` (throwaway Postgres, fake streaming OpenRouter that can call tools, fake MCP server, fake page on the VM bridge; wgd-agent built) | docs/AGENT.md: docs/AGENT.md: gateway key and member, me, threads (client ids, idempotent, per owner), message streamed word by word over SSE, saved whole, persona and LLM_PARAMS in the request, duplicate message, busy (409), late listener gets the partial text, cancel, provider error, persona re-read, history across a restart, delete; tools with the member's bearer (none without one), server instructions, tool call and result, gate (waiting, kept across a restart, allow, deny, `+code` rule, closed by writing), images (to the model, served back, type and count limits; without vision: saved for image_read, a note only the model sees); code workspace (frame and its CSP, `/mcp/vm` bearer, bridge refusals, `code__vm_*` tools, call to the page and back, errors, status) | 82/82 |
| Backups | `tests/backup.sh` (self-contained: SeaweedFS S3 in Docker, a synthetic team, a throwaway key; wgd built) | §8 Backups: backup.sh line and object, same-day pruning, a failing team (FAILED, exit 1, others go on, no staging left), age only (no plain text, wrong key fails), contents, `wgd backup list`, `restore --to` (identical files, modes, links; dump; volume), wrong key, `restore --apply` (database with pgvector, objects made after the backup gone, previous database kept; volume with owners; files, previous ones kept, others untouched; containers stopped and started), retention (day/ISO week/month) | 13/13 |

Tests run in throwaway alpine containers on the stack network; secrets come
from gopass/customer.env through the environment. Headless Chrome checks:
`zenika/alpine-chrome` (URLs with credentials break `fetch()`: use a small
proxy adding basic auth, like a browser).

## 14. Runbooks

### Local development

```sh
nix develop
cargo build --release --manifest-path cp/Cargo.toml && alias wgd=$PWD/cp/target/release/wgd
wgd up lagouttedor && wgd status
# browser: http://127.0.0.1:3101
```

### New customer

```sh
wgd new-customer <id> --name "<Name>" --domain <email-domain>
# edit .data/customers/<id>/ws/customer.toml ([[users]]), commit, push
wgd set-password <id> <login> --generate      # per user
wgd up <id> && wgd sync-users <id>
# edit ws/assistant/assistant.toml and context.md, commit, push
wgd persona <id>
```

### Server deployment

See [deploy.md](deploy.md): `deploy`, `sync-users --remote`,
`connect-mcp --remote`.

### Another machine

```sh
# the gopass store (wagudesk/** and the westixy/* entries named in
# wagudesk.toml) must already be on the new machine
git clone https://github.com/wagudesk/wagudesk && cd wagudesk
nix develop; cargo build --release --manifest-path cp/Cargo.toml
cp/target/release/wgd restore lagouttedor
```

### Restore a team from a backup

```sh
wgd backup list lagouttedor                       # what there is
# look first: decrypted here, nothing changed on the server
wgd backup restore lagouttedor latest --to /tmp/lagouttedor-check
# put it back on the server (stops the team's chat for a minute)
wgd backup restore lagouttedor 20261210 --apply --remote
```

After `--apply`, the previous state stays on the server until removed by
hand: the database `ironclaw_pre_restore_<time>` (`DROP DATABASE`) and
`customers/<id>/.pre-restore-<time>/`. If the server itself is lost:
`wgd restore <id>` and `wgd deploy <id>` on a new one, then the restore
above. Without gopass: `--identity <age key file>`, using the team's key
or a key of `[backup] recipients`.

### gopass incident recovery

The store is a git repo (`~/.local/share/gopass/stores/root`); every write
is a commit. To restore entries: find the last good commit (`git log`),
`git checkout <commit> -- <paths>.gpg`, commit.

## 15. First customer: La Goutte d'Or

Prospect: jewellers Aline and Dana, Préverenges (lagouttedor.ch, PrestaShop
by webromand.ch). Customer id `lagouttedor`, repo `wagudesk/ws-lagouttedor`.

- **Redesign proposal** (`sites/main`): their texts (lightly corrected), 18
  pieces with current prices (12 diamond rings, gold ring, necklace, 3
  earrings; the 13th diamond ring is on their page 2, missing), pages
  Alliances, L'atelier, Contact, Taille de bague. Images hotlinked from
  their site (`large_default` 800×800, `img/cms/…`), logo made transparent
  (`static/images/logo.png`). "Boutique en ligne" links to their current
  shop.
- To confirm with them: the address (3 different ones on their site), email
  `info@lagouttedor.ch` (decoded from an obfuscated link), new copy (hero
  text, closing block).
- Users: `aline@lagouttedor.ch` (admin, login `aline`), `dana@…` (member,
  `dana`); local test passwords `aline`/`dana` (refused by `deploy`:
  generate strong ones).
- Local: stack on `127.0.0.1:3101`, preview `127.0.0.1:8080` (manual).

## 16. Status, known issues, next steps

Live on quizz-vps (2026-12-10), two teams (wagulu, lagouttedor), each with
IronClaw, the gateway, Postgres and mcp-site, mcp-git, mcp-vm, mcp-compta,
mcp-mail, mcp-dns, mcp-llm:

- sign-in: wgd-auth (Infomaniak, Google, password), §6;
- AI credit and model: wgd-llm + mcp-llm, per-team presets, §11g;
- paid extra credit: Stripe packs (event destination live; Checkout page
  checked, no real payment made yet);
- superadmin page (`/admin`) and team page (`/team/<id>`), §11g;
- telemetry: container logs and Caddy metrics to Grafana Cloud, §8.

Not live:

- backups (§8): code merged; waits for the Infomaniak bucket and gopass
  `wagudesk/backup/s3`, then `[backup] enabled` and `wgd backup install`.

Tried only partly:

- compta (§11d): reads checked on compta.wagu.lu, no write yet;
- mail (§11e): reads checked, no send yet;
- DNS (§11f): reads checked on wagu.lu, no write yet;
- the site editor (§11): content and design tools, tool-calling
  reliability of the model on templates and CSS still to measure; photo
  upload missing (image URLs only).

Next:

1. **Replace IronClaw** (side quest, 2026-12-10): IronClaw is unlikely to
   stay maintained. Reimplement what we use of it in Rust, inspired by
   goose's stack (rmcp, agent-client-protocol, axum, tokio, reqwest,
   schemars, opentelemetry). First an inventory of what we use (WebUI,
   accounts and tokens, MCP client, persona, gateway API, projects), then
   a design.
2. **Self-service** (members, BYOK, team secrets, sites, personal GitHub,
   teams from the superadmin page): needs the server control plane,
   `docs/CONTROL-PLANE.md` (proposal, not validated; a lighter variant,
   a small server agent for a few actions, is on the table).
3. Traces (OpenTelemetry): with the IronClaw replacement.

Known issues:

- `features.reborn_projects: false` (shared projects hidden in the WebUI);
  `global_auto_approve: true` / `agent.auto_approve_tools: true`.
- WebUI display name "IronClaw / Gateway session".
- `rustls::crypto::ring::default_provider` deprecated (kept: no aws-lc build
  deps in the alpine builder).
- Customer numbering = count of local customer dirs: create customers on one
  machine (or `restore`) to keep ports/networks stable.
- Persona: the model may still state imprecise facts (e.g. invented
  registrar names) despite the rule; keep `capabilities.md` in step with the
  tools.

## 17. Decision log

| Date | Decision | Why |
|---|---|---|
| 2026-12-08 | IronClaw without nixontab, one instance per customer | multi-user works in one instance; no tenant isolation |
| 2026-12-08 | MCP servers in Rust (rmcp), sites in Hugo, workspaces as private GitHub repos, sops + age | user choices |
| 2026-12-08 | Infomaniak OpenAI-compatible LLM | user's provider |
| 2026-12-09 | OpenRouter, one key per organization (10 USD/month), preset deepseek-v4.1-flash on inceptron/fp4 with reasoning | user's choice; spending capped per customer |
| 2026-12-09 | Images: `image_read` in mcp-site (attachments from IronClaw's workspace, read-only; vision model called by the tool) | IronClaw cannot pass images to the model; site photos (alt text) fit there too |
| 2026-12-09 | Brand: logo "w présent", ink + purple, Inter / Space Grotesk; WebUI in French, named Wagu | user's choices (purple over orange) |
| 2026-12-08 | Caddy (not nginx) for gateway, edges, previews | user preference |
| 2026-12-08 | Login through a Caddy gateway (basic auth + gateway keys) | IronClaw has no passwords; tokens stay server-side |
| 2026-12-08 | Host-network edges, no Docker port publishing | WSL2 mirrored networking |
| 2026-12-08 | Previews: public unguessable link; publish: local live site first; only the admin publishes | user choices |
| 2026-12-08 | Production on quizz-vps, `*.desk.wagu.lu`, mcp-site through the public edge with a bearer per user | IronClaw denies private IPs for hosted MCP (hard-coded) |
| 2026-12-08 | Self-hosted fonts | GDPR (Google Fonts) |
| 2026-12-08 | quizz-vps: wagudesk behind the host's existing Caddy (import), Docker installed, 2 GiB swap | 80/443 already served (quizcan.app, compta, nixontab); 1.9 GiB RAM |
| 2026-12-08 | `<id>.<domain>` = the site, `chat-<id>.<domain>` = the WebUI | user choice |
| 2026-12-08 | Assistant "Wagu", French, *tu* by default, joyful pedagogue, one optional suggestion | user choice; persona via SYSTEM.md (only wired identity source) |
| 2026-12-08 | Site editor: the server's workspace clone is the source of `main` (live), synced with GitHub by a per-customer deploy key (write, one repo); `wgd deploy` no longer rsyncs the workspace | publications from the chat must survive deploys and reach GitHub; user choice |
| 2026-12-08 | Previews at `preview-<id>.<domain>`: unguessable link -> cookie, build served at the host root | user choice (public link); content links like `/x/` break under a sub-path |
| 2026-12-08 | Design editing by the assistant (templates, CSS, JS, settings): anyone prepares, an admin chooses and publishes; a proposal is a git branch (mirrored on GitHub), publishing merges it into main | user choice |
| 2026-12-08 | Sites self-hosted only: CSP on site and previews (scripts, styles, fonts from the site; images from https) | user choice; GDPR (visitors' IPs) |
| 2026-12-08 | Hugo builds under a lock merged by mcp-site (no exec, getenv, remote resources, custom dirs) | the assistant edits templates and hugo.toml |
| 2026-12-09 | Code workspace: a throwaway unkernel VM (fixed Alpine image) in the user's chat page, driven through mcp-vm (MCP <-> WebSocket bridge), opt-in module `code` | user choice; isolation without server RAM (quizz-vps: 1.9 GiB); IronClaw's own shell runs in its container next to its secrets |
| 2026-12-09 | Accounting: a separate MCP server `mcp-compta` (Dolibarr REST API), module `compta`; writes for admins only, with `confirmed: true` after the user's explicit yes | user choice (separate server); Dolibarr's own user rights bound the key |
| 2026-12-09 | `sso_domain` may be a list of domains | wagulu's admin signs in with an address outside wagu.lu |
| 2026-12-09 | The site goes into the code workspace and back by archives (`vm_import_site`, `vm_export_tar` -> `load_from_vm`), mcp-site and mcp-vm talking directly with an internal key | user choice; the VM cannot clone the private workspace repo; changes still land in a proposal with the site editor's checks. **Replaced the same day by mcp-git (below)** |
| 2026-12-09 | Split: `mcp-git` (generic: the workspace and any repository of the org) holds the code, its tools, branches and rules, git over HTTP for the VM; `mcp-site` keeps proposals, previews, publication and is the workspace's check | user choice ("tout ce qui est relatif à la gestion de code va dans mcp-git", any repository); one place for git and GitHub; the VM works with plain git instead of archives |
| 2026-12-09 | A commit that breaks the site's build is refused, not saved and reported | the check runs before the branch moves (tools and pushes alike) |
| 2026-12-09 | Mail: a separate MCP server `mcp-mail`, generic IMAP/SMTP (Infomaniak, Gmail presets), shared and personal mailboxes; read, drafts, and send only after an explicit yes, bound to the exact message by a code | user choice (read + drafts + validated send; both kinds of mailbox; as gaston, but generic) |
| 2026-12-09 | DNS: our own MCP server `mcp-dns` (Infomaniak API) rather than a community Infomaniak MCP; only the customer's zones, wagudesk's domain always protected, writes for admins after a yes bound by a code | user choice (no official Infomaniak MCP; community ones need a broad token and expose far more than DNS) |
| 2026-12-09 | The VM reaches mcp-git as `git.internal`, served by mcp-vm's WISP relay (TCP pipe), with an 8 h token per user and repository in the clone's config | no hole in the egress policy; no GitHub credentials in the VM; the token is the user's own rights, short-lived |
| 2026-12-10 | Code workspace kept in the user's browser (OPFS disk per login, base image in Cache Storage), reset by a button; nothing on the server | user choice ("survivent un reload … sans stocker le contenu sur le serveur") |
| 2026-12-10 | Sign-in: a central wgd-auth (OpenID Connect: Infomaniak first, Google second) at auth.<domain>, gateways ask it on every request (forward_auth); a one-time ticket hands off to a host-only cookie per chat; basic auth only for local stacks | user choice (basic auth "fonctionne deux minutes"; central service, one OAuth app per provider; base of the self-service and superadmin pages); no shared cookie on sibling hosts running customers' scripts |
| 2026-12-10 | Telemetry through the server's existing OpenTelemetry collector: wgd adds an overlay config file (logs from journald named per compose service, Caddy metrics of each gateway on an internal :2020) rather than its own collector or Loki/Prometheus | user choice (the collector already exports to Grafana Cloud); the operator's config untouched; nothing new published |
| 2026-12-10 | LLM credit and model from the chat: a central wgd-llm holds OpenRouter's management key (never in a team's stack); each stack's mcp-llm asks it with a per-team key from the team's network; extra credit kept until used (limit = monthly + extra left, settled each month); one preset per team; a curated model list in wagudesk.toml | user choices (admins after an explicit yes; credit kept until used; curated list); the management key can make and change every key |
| 2026-12-10 | Backups: one archive per team per day, encrypted with age for the team's existing workspace key (public keys only on the server), to Infomaniak Object Storage (S3 on Ceph), by a systemd timer; restore decrypts on the operator's machine | user choice ("encrypter par organisation et mettre ça sur un s3 infomaniak"); a server or bucket leak reveals nothing; tools in an image, nothing installed on the host |
| 2026-12-10 | Extra AI credit is paid with Stripe (superadmins free): fixed packs in CHF with a margin, no invoice, live keys; Stripe API v2 where it exists (customer accounts, event destination with thin events), Checkout Sessions v1 for the payment; the session read back from Stripe before crediting, pending ones re-checked | user choices (packs, CHF + margin, no invoice, live); v2 has no payment API; an event is only a pointer, a lost one still credits |
| 2026-12-10 | Superadmin page in wgd-auth (sessions and superadmins already there), LLM actions through a separate admin API of wgd-llm (own key, wgd-auth's address only) rather than giving wgd-auth the management key | roadmap step 1 (user); the management key stays in one place |
| 2026-12-10 | Team page in wgd-auth for team admins: buy packs (Stripe Checkout through wgd-llm, back to the page), model, purchases, members read only; BYOK and member changes wait for the server control plane | roadmap step 2 (user); a team's OpenRouter key lives in its stack env, written by `wgd` from the laptop: switching to the team's own key needs the stack restarted with it |
| 2026-12-10 | Replace IronClaw with our own agent server in Rust, inspired by goose's stack (rmcp, agent-client-protocol, axum, opentelemetry) | user ("ironclaw a peu de chance d'être maintenu"); the rest of wagudesk is Rust and axum already |
| 2026-12-10 | The code workspace moves into wgd-agent (`agent/src/vm/`): still MCP (`/mcp/vm` on loopback, the member's bearer), no separate mcp-vm process; its bridge, WISP and frame under the new page (`/v2/vm/`); IronClaw's WebUI loses its Terminal | user choice: one server fewer, the workspace a first-class part of the agent and its page |
