# Step 3: the control plane on the server (design)

Status as of 2026-12-10: **D1 to D6 decided** (the recommendations, §8).
**Phases 1 and 2 coded, tested and installed on quizz-vps** (§10).
On main: phases 3 (team secrets) and 4 (teams from the superadmin page)
coded and tested here (`tests/cp.mjs`), not installed; the team's GitHub
in §11, what comes next in §12.

## 1. Why

Today, every action that changes a team goes through `wgd` on the
operator's laptop, because only the laptop has:

- the **secrets** (gopass `wagudesk/…`): the teams' OpenRouter keys,
  gateway passwords, members' MCP bearers, mail passwords, DNS token,
  workspace age keys, the org's GitHub PAT;
- the **right to act** on the server: `ssh quizz-vps` (docker group),
  `rsync`, reloading the host's Caddy;
- the **GitHub PAT** that creates the `ws-<id>` repos and registers the
  deploy keys.

So the web pages (wgd-auth) cannot do anything that touches a team's
stack. What is blocked:

| Need (TODO) | Why it is blocked |
|---|---|
| BYOK (the team's OpenRouter key) | the key is in the stack's `secrets.env`, written by `wgd deploy`; it must be rewritten and the agent restarted (and mcp-site, mcp-llm, which also have it) |
| Members: add, remove, change role | `wgd sync-users` and `connect-mcp`: `users.caddy`, wgd-auth's file, the agent's `members.json`, MCP bearers in gopass, the MCP servers' `users.json` |
| Self-service team secrets (mail, DNS, hosting) | in gopass and in `secrets.sops.yaml` (age key on the laptop) |
| Add a site | new Hugo folder in the workspace, host name, route in the host's Caddy |
| Personal GitHub (personal projects) | repos and deploy keys created with the org's PAT |
| Create, edit, delete a team (superadmin) | `new-customer` + `deploy` + `connect-mcp`, all on the laptop |

## 2. The principle

A **`wgd-cp`** service runs on the server. It does what `wgd` does today
from the laptop, with its own secrets. The laptop becomes a client.

```
 browser ────> wgd-auth (/admin, /team/<id>)
                  │  who? (signed session)         ┌──────────────┐
                  └── wgd-cp API (key + address) ─>│   wgd-cp     │── docker compose (stacks)
                                                   │ (server)     │── host's Caddy
 laptop: wgd ── ssh quizz-vps wgd … ──────────────>│              │── GitHub (repos, keys)
                                                   │  secrets     │── wgd-llm (config)
                                                   │  vault       │── wgd-agent (members)
                                                   └──────────────┘
```

- **Same code.** `wgd-cp` is the `wgd` binary itself, in `wgd serve`
  mode. The current commands (`deploy`, `sync-users`, `connect-mcp`…)
  become functions called either by the CLI or by the API. No second
  implementation.
- **Config files stay in git.** `customer.toml` is already in the
  `ws-<id>` repo. `wgd-cp` changes it with a commit (author: the person
  who acted), which gives history and rollback for free. **Decision D4.**
- **Secrets go into a vault on the server** (§4), no longer in gopass.
  gopass becomes a backup copy, exported on demand.

## 3. Where and how wgd-cp runs

**Decision D1: on the host (recommended) or in a container.**

- **Recommended: a systemd service on the host**, user `wgd` (docker
  group), with a single sudo right: reload Caddy. It already has
  everything `wgd deploy` uses over SSH: docker compose, the host's
  Caddy, `/opt/wagudesk`. systemd hardening (`ProtectSystem=strict`,
  `ReadWritePaths=/opt/wagudesk /var/lib/wgd`, `NoNewPrivileges`…).
- Other option: a container with the docker socket. Same real rights (the
  docker socket is as good as root), more plumbing for Caddy and rsync.
  Nothing to gain.

**API.** HTTP on `172.30.250.1:8100` (the gateway of the `wagudesk-auth`
network), reachable only from wgd-auth. Same scheme as wgd-llm's admin
API: key `X-Wgd-Cp-Key` (gopass `wagudesk/auth/cp-key`) **and** source
address 172.30.250.10. Nothing public. The host firewall refuses 8100 on
other interfaces.

**Who decides.** wgd-auth only says *who* acts (the session's e-mail).
**wgd-cp checks the right itself**: it holds the list of teams, members
and roles (it is the one that writes wgd-auth's user file). A request is
therefore `{actor, team, action, parameters}`. If wgd-auth were
compromised, it could only act on behalf of a real e-mail, within that
e-mail's rights.

**The laptop.** `wgd <command>` runs `ssh quizz-vps wgd <command>`:
authentication stays the SSH key, there is no new entry point. Purely
local commands (`up`, `down`, `status` of local stacks) stay local.
**Decision D5.**

**Long tasks.** A deployment takes one to three minutes. The API answers
right away with a task number. The task runs in the background, one at a
time per team, with its log lines kept. The page shows the status and
asks again every 2 s until the end.

## 4. Secrets

**Decision D2: a vault of age files (recommended) or OpenBao.**

Recommended: `/var/lib/wgd/secrets/`, one file per secret, encrypted
with age for two recipients:

1. the **server key**, in a systemd credential
   (`LoadCredentialEncrypted=`, bound to the TPM if there is one,
   otherwise to `/var/lib/systemd/credential.secret`);
2. the **operator key** (their personal age key), to be able to read and
   export everything from the laptop without the server.

The paths reuse gopass's (`<id>/openrouter/key`, `<id>/mail/<account>`…),
so migration is a copy. A `wgd secrets export` command rebuilds the
laptop's gopass.

OpenBao (free fork of Vault) would bring fine-grained rights and leases,
but it is one more service to run, unseal and back up, for a single
client (wgd-cp). Not now.

What this honestly changes: the server **already** has in clear text
what it needs to run the stacks (`customer.env`, `secrets.env`, the
OpenRouter management key in wgd-llm, the Stripe key). What is new on
the server:

- **the org's GitHub PAT.** It must be replaced by a **GitHub App**
  (one-hour tokens, per-repo rights, revocable without touching the
  rest). **Decision D6**;
- **the teams' private age keys.** See D3, this is the delicate point.

**Decision D3: backups.** Today a backup is encrypted for the team
workspace's age key, **which only the laptop has**. This is what makes
backups unreadable for the server and the bucket. But that same key
opens `secrets.sops.yaml`, which self-service will have to change from
the server.

- **Recommended: separate the two uses.** Each team gets a new **backup
  key**, whose private part stays off the server (the operator's gopass,
  plus an offline copy). The current workspace key stays for sops, and
  the server holds it. Backups stay unreadable from the server.
- Other option: the server also keeps the backup key. It is simpler, but
  a server leak then also opens the backups.

## 5. What the API allows (and to whom)

| Action | Who | What wgd-cp does |
|---|---|---|
| View the team | team admin, superadmin | read (already done on the LLM side) |
| Add or remove a member, change a role | team admin, superadmin | commit in `customer.toml`, then `sync-users` and `connect-mcp` for that member, then wgd-auth's file |
| Gateway password | the member themselves | `set-password` + `sync-users` |
| BYOK: set or remove one's OpenRouter key | team admin | checks the key (one call to OpenRouter), stores it in the vault, rewrites `secrets.env`, restarts the agent; tells wgd-llm "BYOK" (no more limit management, credit badge hidden, packs not offered) |
| Team secrets (mail, DNS, accounting; hosting later) | team admin | **write only**: a secret is never shown again, only replaced or deleted; then restart of the service concerned (§9, phase 3) |
| Add a site | team admin, within the team's limit | Hugo folder in the workspace (commit), host name `<site>-<id>.<domain>`, route in the host's Caddy, first build |
| The team's GitHub | team admin | wagudesk's GitHub App installed on the team's org (or account); its chosen repos become `[[git.repos]]` (`owner`), reached by mcp-git over HTTPS with an installation token (`cp/src/gh_app.rs`) |
| Create a team | superadmin | `new-customer` + `deploy` + `sync-users` + `connect-mcp`, in one task |
| Edit a team (name, modules, plan) | superadmin | commit in `customer.toml` + redeploy |
| Delete a team | superadmin, typing the identifier to confirm | backup first, then stop, removal from the host's Caddy, of the keys (OpenRouter, wgd-llm, GitHub); the repo is **archived**, not deleted; data is kept 30 days then erased |

Each action writes an audit line (journald, so Grafana) and an entry in
the team's history, shown on the pages.

## 6. Build order

Each phase can be delivered and tested on its own.

1. **Foundations.**
   - `wgd serve`, the vault, `wgd secrets migrate` (gopass to the
     server, over ssh stdin) and `wgd secrets export`;
   - the laptop's commands go through `ssh quizz-vps wgd …`;
   - no page changes.

   *Test: a full deployment started from the server gives the same stack
   as before.*
2. **Members and BYOK**: on the team page and the superadmin page.
3. **Self-service team secrets**, with the backup key separation (D3).
   *Done without touching sops: the secrets read by the stack are in the
   vault (§9, phase 3); D3 is still to do before putting backups
   online.*
4. **Teams from the superadmin page**: create, edit, delete.
5. **Add a site**, with a limit per team (free for now).
6. **The team's GitHub**, via the GitHub App (D6): coded and tested locally (2026-12-10), the App is still to be created (§11).

Phase 1 is the biggest: get `wgd`'s logic out of `println!` and direct
gopass calls, so that it runs the same as a CLI and as a service.

## 7. Risks

- **The server becomes the sensitive point.** Today, taking the server
  gives neither the GitHub PAT nor the age keys. Afterwards, it does.
  This is mitigated by the GitHub App (D6), the backup key off the server
  (D3) and the vault encryption (D2), but the risk is real. It is the
  price of self-service.
- **A single server.** If quizz-vps goes down, self-service goes down too
  (like the stacks). The gopass copy (`secrets export`) makes it possible
  to start again from another server with `wgd` on the laptop.
- **Concurrent writes**: the laptop and the page on the same team. One
  task at a time per team (lock in wgd-cp), and commits in
  `customer.toml` fail cleanly if the repo has moved.

## 8. Decisions (made on 2026-12-10)

| | Question | Decision |
|---|---|---|
| D1 | wgd-cp on the host or in a container | host, hardened systemd service |
| D2 | secrets vault | age files (server key + operator key) |
| D3 | backups | new backup key per team, private part off the server |
| D4 | where team config lives | `customer.toml` in `ws-<id>`, changed by commit |
| D5 | the laptop | client via `ssh quizz-vps wgd …` |
| D6 | GitHub on the server | GitHub App rather than the org's PAT |

## 9. What is coded

- **Secrets** (`cp/src/secrets.rs`): gopass on the laptop, age vault on
  the server (`[server] vault`), same paths. Each file is encrypted for
  the server key and the operator key (`.recipients`).
  `wgd secrets init|migrate|export` (and `import`/`dump`, called over ssh).
- **Server mode** (`[server] local = true`): what `wgd` does over SSH runs
  in place (`sh -c`, local rsync); no image is built there
  (`deploy --images …`, otherwise checked to be present).
- **Laptop client** (`[deploy] cp = true`, opt-in): `sync-users`,
  `connect-mcp`, `persona` (`--remote`), `member`, `byok`, `set-password`,
  `mail-password`, `dns-token`, `llm`, `site` go through
  `ssh <ssh> wgd …`. `deploy` builds and sends the images from here,
  rsyncs `stack/` to `cp_root`, then starts the deployment there.
- **Members and BYOK** (`cp/src/team.rs`): `wgd member <id> add|remove|role`
  (any address: `sso_domain` is now only informational; commit in
  `customer.toml`, author = who acts, then sync-users + connect-mcp; a
  removed member's MCP bearer is deleted, and their personal memory
  `repos/users/<login>.git` moved to
  `repos/users/.departed/<login>-<date>.git`, erased after 30 days by
  mcp-git, their threads by the agent: docs/MEMORY.md lots 5 and 6),
  `wgd byok <id> set|remove` (key checked with OpenRouter, `secrets.env`
  and the model rewritten, agent/mcp-site/mcp-llm recreated, rollback if
  applying fails). `wgd byok <id> set-endpoint` (stdin: the key, then
  `url:` and `model:`): an OpenAI-compatible endpoint of the team (vault
  `<id>/llm/endpoint`, checked before being kept: key, model, tool call,
  image reading, see [SELF-HOSTING.md](SELF-HOSTING.md)); the agent and
  image reading use it, wgd-llm treats the team as BYOK (no wagudesk
  credit), the agent counts no cost (`LLM_OWN=1`); `remove` goes back to
  the default. In prod for wagulu since 2026-12-11 (mammouth.ai,
  `claude-fable-5.1`). `wgd member <id> github <email> [login]` and
  `add --github`: the member's GitHub account (`github = "<login>"` in
  `customer.toml`). `cp/src/gh_sync.rs` invites that account as a
  collaborator (write) on the `ws-<id>` repo with the org's PAT, and
  removes access when the member leaves or the account changes. Only the
  accounts wgd invited itself are removed (`managed` in the team's
  `github.json`). An account that already had access (org owner, added
  by hand) never goes in, even if a member names it: GitHub answers 204
  instead of 201, and wgd does not invite it (fixed on 2026-12-10:
  before, every named account was marked as managed, so removable). The
  `github.json` files written before keep the list from then:
  `managed: ["westixy"]` on wagulu, with no effect since an owner is not a
  direct collaborator. The status (invited, access) is re-read from
  GitHub every 5 min at most. An account unknown to GitHub is refused
  right away (422). History: `.data/customers/<id>/history.jsonl` and an
  `audit {…}` line on stderr.
- **API** (`wgd serve`, `cp/src/serve.rs`): key + source address, rights
  re-checked, one task at a time per team (409), task log.
- **The team's GitHub** (`cp/src/gh_app.rs`): §11.
- **Pages** (`ui/auth`, wgd-auth's API `api.rs`, `CP_URL`/`CP_KEY`):
  editable members (with their GitHub account and its status) and the
  team's key on the team page and the superadmin page, task banner
  re-requested every 2 s.
- **wgd-llm**: a `byok` team has no limit, no credit, no packs, no
  preset; the chat hides the gauge.

### Phase 3: team secrets (coded, tested here)

- **What is actually read.** The secrets the stack uses are not in
  `secrets.sops.yaml` (created by `new-customer`, never read by any code)
  but in the vault, at the gopass paths: `<id>/mail/<account>`,
  `<id>/dns/<provider>`, `<id>/dolibarr-api-key`. Self-service therefore
  writes there, like `wgd mail-password` and `wgd dns-token`. **sops is
  not touched**, the server does not need the workspace's age key for
  this: D3 is not a prerequisite for this phase (see the remark below).
- `wgd team-secret <id> set|remove <mail <account>|dns|compta>` (value on
  stdin, one line, 4096 characters at most, spaces kept): stored in the
  vault, then `secrets.env` rewritten and **only** the service concerned
  recreated (`mcp-mail`, `mcp-dns`, `mcp-compta`); if that fails, the
  previous value is put back. History `secret.set` / `secret.remove`
  (which secret, by whom, never the value).
- The slots come from `customer.toml`: one line per `[[mail.accounts]]`
  mailbox, DNS if the module is on (or zones listed), accounting the
  same. Self-service creates neither mailbox nor zone: it fills the
  secrets of what the operator configured.
- API: `POST /v1/teams/<id>/secrets {by, kind, account, value}` and
  `/secrets/remove` (team admin or superadmin); `GET` gives
  `set: true|false` for each slot, never the value. Team page and
  superadmin page: « Secrets de l'équipe » (Team secrets) panel (fill in,
  replace, delete). wgd-auth does not log the value.
- **Not done: "hosting".** `secrets.example.yaml` plans `site.deploy`
  (SFTP/FTP/rsync to external hosting), but nothing reads it: there is no
  deployment to external hosting. To add when that feature exists (same
  mechanism, one more slot).
- **Open questions (non-blocking).** (1) A personal mailbox (`owner`):
  should its owner be able to set their own password without being an
  admin? Today, only admins (as written in §5). (2) Check the value
  before keeping it (IMAP connection, DNS API call), as for BYOK? Not
  done: a wrong value shows up in use (the tool answers "not connected").
- **Security remark (D3), see also phase 4.** `wgd secrets migrate`
  copies all of `<prefix>/` into the vault, so also `<id>/age`, the key
  that encrypts backups. The server can therefore already read the
  backups, which D3 wanted to avoid. Backups are not online yet: to fix
  before (new backup key per team, outside the vault, and `migrate`
  excluding it), independently of self-service.

### Phase 4: teams from the superadmin page (create, edit: coded, tested here; delete: §12.1)

- **Create**: `wgd team <id> create --name … --domain … [--admin <e-mail>
  --admin-name <name>] [--memory files|cards]` = `new-customer` (the
  first admin written in `customer.toml` before the first push, commit on
  behalf of the superadmin), then with `--remote`: `deploy`,
  `sync-users`, `connect-mcp`, in one task. API `POST /v1/teams {by, id,
  name, domain, admin_email, admin_name}` (superadmins), checked first
  (identifier, team already there, name, domain, first admin's address);
  only one creation at a time (each takes the first free number, 1 to
  249: network 172.30.<n>.0/24 and port base+n; never that of a team
  still there, nor wgd-auth's 250; the laptop's `new-customer` also goes
  through the server, which does the numbering). Superadmin page:
  « Nouvelle équipe » (New team) button, the task followed
  (`GET /api/admin?task=`) until the new team is shown.
- **Images**: wgd-cp never builds. It deploys with the images the team
  already runs (its `customer.env` on the server) or, for a new team,
  those of the team deployed last. A newer version arrives at the next
  `wgd deploy` started from the laptop.
- **On the server**: the team's age key is made by wgd (no more need for
  `age-keygen`); without `sops`, `secrets.sops.yaml` is skipped (nothing
  reads it). The new team's keys are in the vault; the laptop has them
  after `wgd secrets export`, and its local state with `wgd restore <id>`
  if it needs it.
- **Edit**: `wgd team <id> set [--name] [--module code|runner|mail|compta|dns=on|off]… [--memory cards|files]
  [--monthly-usd <n>|default]`: commit in `customer.toml`, then redeploy
  with the same images. "Plan" = the monthly AI allowance
  `[llm] monthly_usd` (more than 0 up to $1000; empty = the one in
  `wagudesk.toml`). API `POST /v1/teams/<id>/settings` (superadmins),
  superadmin page: « Réglages de l'équipe » (Team settings) panel. Memory
  as cards (`[agent] memory`, `--memory`, API
  `{"memory": "cards"|"files"}`, no button in the page yet):
  docs/PROJECT.md §11b "Memory as cards" (switching over and back, team
  by team). Mailboxes and DNS zones stay set by the operator in
  `customer.toml`.
- **Failure midway**: if creation fails after `new-customer` (repo and
  state made), creating it again is refused (the team exists); you finish
  with a « Réglages » (which redeploys) or `wgd deploy <id>` from the
  laptop.
- History `team.create`, `team.settings`; `GET /v1/teams/<id>` also gives
  `modules`, `monthly_usd`, `superadmin`.
- **Not coded: delete.** The design leaves choices open (§12.1).

## 10. Installation on quizz-vps (to do together)

Choices made at installation (2026-12-10): wgd-cp runs as the SSH user
(`debian`), the same as the commands sent over SSH (a single owner for
`/opt/wagudesk`; the docker group is as good as root anyway); the vault
key is a 0400 file of that user, `/etc/wagudesk/vault-key`
(`[server] identity`), read the same way by the service and over SSH (a
systemd credential would not be readable over SSH). No firewall rule:
`172.30.250.1:8100` is reachable only from the host and the containers,
and wgd-cp answers only `172.30.250.10` with its key.

Each step, from the laptop, with agreement:

0. `wgd server install show`: the server's `wagudesk.toml` and the
   systemd unit, without touching anything.
1. `wgd server install binary`: static wgd (musl, `build/Dockerfile --target host-wgd`)
   in `/usr/local/lib/wagudesk/wgd`, the wrapper `/usr/local/bin/wgd`
   (`--root /opt/wagudesk/cp`), `/etc/wagudesk` (0700).
2. `wgd server install config`: the server's `wagudesk.toml`
   (`[deploy] cp` removed, `[server] local, vault, identity, listen,
   allow_from`) and `stack/` in `/opt/wagudesk/cp`.
3. An operator age key (gopass `wagudesk/operator/age`), then
   `ssh quizz-vps wgd secrets init --operator <age1…>` (creates the
   server key), then `wgd secrets migrate` (gopass → vault,
   `.data/customers` → `cp_root`).
4. `wgd server install service`: the `wgd-cp` unit (hardened,
   User = SSH), enabled, `/health` checked.
5. `[deploy] cp = true` in the laptop's `wagudesk.toml`, then
   `wgd auth up --remote`: it first brings back the server's secrets
   (including `auth/cp-key`, created by wgd-cp) and the workspaces, then
   gives `CP_URL`/`CP_KEY` to wgd-auth.
6. Check: a test member added then removed from the team page, a
   `wgd deploy <id>` going through wgd-cp.

Then, on each update: `wgd --debug release` (`docs/deploy.md`,
`cp/src/release.rs`) does steps 1, 2 and 4 if the binary, the config or
the unit changed, then 5, then redeploys the teams one by one, with
their checks. `wgd server install binary` also restarts wgd-cp if it is
running.

Rollback: `[deploy] cp = false` on the laptop (gopass stays up to date
through `wgd secrets export`), `systemctl disable --now wgd-cp`.

## 11. The team's GitHub (the wagudesk App)

Coded and tested locally on 2026-12-10 (`cp/src/gh_app.rs`,
`tests/cp.mjs` with a fake GitHub, `tests/git-mcp.mjs` for token HTTPS).

- **Connecting**: on the team page, « Connecter GitHub » (Connect GitHub)
  leads to `github.com/apps/<slug>/installations/new?state=…` (state
  signed by wgd-auth: the team, who, 30 min). The admin installs the App
  on their org or account and chooses the repos it sees. GitHub comes
  back to `https://auth.<domain>/github/callback` with the installation
  and an OAuth code for the user. wgd-auth checks the state (same person
  signed in, still admin), wgd-cp exchanges the code and takes the
  installation only if that user sees it (`GET /user/installations`): an
  installation number alone proves nothing. `customer.toml` gets
  `[github] installation, account` (commit, author = who acts).
- **Repos**: the page lists what the App sees; the admin adds one (name
  for the assistant, description, write for admins or everyone,
  protected branches in addition to the main one), which becomes a
  `[[git.repos]]` with `owner = <account>`. mcp-git reaches it over HTTPS
  with **an installation token** limited to the added repos (Contents:
  write, 1 h) in `customers/<id>/git/github.token`, renewed in place
  every 50 min by `wgd serve` (`wgd github <id> token` by hand). No
  deploy key, no admin rights on their side.
- **The assistant's pull requests** (2026-12-13, BACKLOG 13,
  `agent/src/github.rs`): a **second installation token**, for the agent,
  in `customers/<id>/agent/github.token` (its AGENT_DIR, 0600 like
  `members.json`), limited to the same repos and to the permissions
  **Pull requests: write, Checks: read, Commit statuses: read,
  Metadata: read** only (not Contents: the agent never pushes), renewed
  with mcp-git's (every 50 min, on deploy, on every change,
  `wgd github <id> token`). wgd-cp first reads the permissions granted
  to the installation (`GET /app/installations/<n>`): if one is missing,
  **no token** (the file is deleted), a clear message on wgd-cp's stderr
  ("no pull requests: the GitHub App's installation N lacks
  pull_requests: write, …"), in the output of `wgd github <id> token` and
  in the `pr` field of the team page (`on`, `off`, `missing: …`).
  Choice: do not turn the feature on rather than give a token that would
  only get 403s; without the file, the agent has neither the tools nor
  the « Pull requests » page. The agent looks at the file on each use:
  written after it started, the feature turns on without a restart;
  deleted, it turns off. Teams without the App (deploy keys): never a
  token.
- **Disconnecting**: their repos leave `customer.toml`, the tokens
  disappear, the installation is deleted. Their repos are never touched.
- **CLI**: `wgd github <id> connect <installation> | disconnect | repos |
  add <name> [--repo --description --branch --writers --protected] |
  remove <name> | token`.

**To do once (Esteban)**: create the App in the wagudesk org
(Settings → Developer settings → GitHub Apps → New):

- name (gives the slug), home page `https://desk.wagu.lu`;
- *Callback URL* and *Setup URL*: `https://auth.desk.wagu.lu/github/callback`;
  tick *Request user authorization (OAuth) during installation* and
  *Redirect on update*;
- webhook disabled;
- repository permissions: **Contents: Read and write**, Metadata: Read,
  and for the assistant's pull requests (BACKLOG 13) **Pull requests:
  Read and write**, **Commit statuses: Read-only**, and if the App offers
  it *Checks: Read-only* (optional since 2026-12-19: without it, the card
  shows commit statuses only); nothing else;
- *Any account* can install it.

**To do for pull requests (2026-12-13), App already created**:

1. github.com → the wagudesk org → Settings → Developer settings → GitHub
   Apps → the App → *Permissions & events* → *Repository permissions*:
   *Pull requests* → **Read and write**, *Commit statuses* →
   **Read-only** (Metadata stays Read-only), *Checks* → Read-only if
   offered (optional); *Save changes*.
2. GitHub then asks **each installation** to accept the new permissions:
   the admin of the team's org or account goes to Settings → GitHub Apps
   (or Integrations → Applications) → the App → *Configure* → banner
   "… is requesting updated permissions" → **Review request** →
   **Accept new permissions**. Until that is done, wgd-cp does not write
   the agent's token and says so (`wgd github <id> token`, `pr` field of
   the team page).
3. Nothing to restart: at the next renewal (50 min at most, or
   `wgd github <id> token --remote` right away), the file appears and the
   team's agent offers pull requests; an admin then allows the repos on
   the « Pull requests » page.

Then: generate a private key (PEM) and a client secret, store them in
gopass (`wagudesk/github-app/key`, `wagudesk/github-app/client-secret`)
and in `wagudesk.toml`:

```toml
[github.app]
id = 123456
slug = "wagudesk"
client_id = "Iv23…"
key_gopass = "wagudesk/github-app/key"
client_secret_gopass = "wagudesk/github-app/client-secret"
```

Then `wgd secrets migrate`, then `wgd --debug release` (wgd-cp with its
config, wgd-auth, the teams: the mcp-git image knows token HTTPS).

## 12. To design: what is still open (2026-12-10, branch `wip/self-service`)

For each point: the options, the recommendation, the questions to
settle. None of this is coded.

### Esteban's decisions (2026-12-10)

They take precedence over the recommendations below. **(?)** = my
interpretation, to be confirmed.

- **Secrets, personal mailbox**: a member can set the password of their
  own mailbox without being an admin. It is up to them to know whether
  they declared it as a team mailbox or a personal one.
- **Delete a team (§12.1)**:
  - credit bought and not used **stays**, it is never taken away (no
    refund, no erasing of the line);
  - the 30-day purge will go through the planned **scheduled task
    system** (docs/BACKGROUND.md, lot 3), later;
  - an **admin can close their own team**, with at least a **double
    confirmation**;
  - no "closed" page: a **404** is enough.
- **Add a site (§12.2)**:
  - **3 sites per team** by default, a limit the superadmin can change;
  - **wildcard DNS** `*.<domain>`: yes, to help Caddy and Let's Encrypt
    (each name already points to the host, certificate obtained on
    demand);
  - starting content: **a basic template**.
- **Guest access (§12.4)**:
  - **1 site per guest, reset every day** (?): limits phishing under our
    domain;
  - credit: **$0.10 at the start, then $0.05 per month** (?);
  - becoming a customer = **taking a subscription**, not defined yet;
    idea for the smallest: **17 CHF per month with $11 of AI credit** (?);
  - **known disposable addresses refused** (list of domains);
  - **no legal pages** (terms of use, privacy) today: to write before
    opening guest access.

Follow-up (2026-12-10, evening):

- **Remove a site**: a team admin, from the team page, with double
  confirmation; the host leaves Caddy, `sites/<name>` is deleted by a
  commit (recoverable in the history). `main` cannot be removed.
- **Own domain**: later; first multi-site on `<site>-<id>.<domain>`.
- **Guests**: option A, one stack per guest, capped: **25 guest teams**
  at most, **$5 of guest budget per month** in total (refused beyond
  that), stack **stopped after 14 days** without a sign-in, **deleted
  after 60**. Guest site: previews only, `noindex`.

Still open: check a secret value before saving it (IMAP, DNS API); the
final archive of a deleted team (recommended: encrypted for the operator
key only); also erase its S3 backups; remove a site; own domain for a
site; total guest budget per month; inactivity delays for a guest team
(stop, deletion).

### 12.1 Delete a team (superadmin)

**Coded (2026-12-24)**: `wgd team <id> delete --confirm <id>` and the
superadmin page's « Zone dangereuse », point 1 as option (a) (a backup
that must succeed), no purge, no undelete yet: see
[the superadmin page's parity](developers/superadmin-parity.md).

§5 says: backup first, stop, removal from the host's Caddy and of the
keys (OpenRouter, wgd-llm, GitHub), repo archived, data kept 30 days then
erased. What is missing to code it:

1. **"Backup first" while backups are not online.** Options: (a) refuse
   deletion as long as `[backup] enabled` is false; (b) a final archive
   on the server, made like a backup (pg_dump, volumes,
   `customers/<id>/`) but encrypted for the **operator key only** (the
   server cannot read it back), kept 30 days; (c) delete without an
   archive. **Recommended: (b)**, plus the S3 upload once backups are
   online.
2. **Who erases after 30 days?** Nothing runs periodically in wgd-cp.
   Options: a daily systemd timer `wgd team purge-expired` (like the
   backup one); or a manual command. **Recommended: the timer**, with an
   audit line per purge.
3. **Undo during the 30 days?** Recommended: yes, `wgd team <id>
   undelete` (superadmin), since nothing is erased yet (volumes kept,
   `compose down` without `-v`, state moved to
   `.data/customers/.deleted/<id>-<date>/`).
4. **Money.** Credit bought (Stripe packs) and not used: lost, refunded,
   or blocking deletion? The managed OpenRouter key: disabled right away
   (no more spending), deleted at purge. The purchase history in
   wgd-llm: kept (accounting), the team marked closed. **To settle: the
   remaining credit.**
5. **Personal data.** Conversations (Postgres), files, S3 backups
   already made (retention up to `keep_monthly` months): also erase the
   team's S3 prefix at purge? **Recommended: yes** (right to erasure), to
   confirm.
6. **Network and port.** `new-customer` takes network `n` = number of
   teams: after a deletion, the next creation would reuse the network of
   a team still there. **Technical prerequisite**: take the first free
   `n` (read from the `customer.env` files). Not a question, to code
   before deletion.
7. **The identifier.** The archived `ws-<id>` repo still exists: a new
   identical `<id>` would fail. Options: identifier taken forever; or
   repo renamed `ws-<id>-deleted-<date>` at purge. **Recommended: renamed
   at purge**, identifier free afterwards.
8. **Who can delete.** §5 says superadmin only. Can a team admin close
   their own team (useful for guest teams, §12.4)? **To settle.**
9. **What visitors see.** The site and the chat disappear from the
   host's Caddy right away (TLS error/404), or a "space closed" page for
   30 days? Recommended: the "closed" page.

Proposed order once settled: network allocation (6), final archive
(1b), `team <id> delete` (stop, edge, keys, repo archived, state moved),
`undelete`, purge timer, superadmin page (type the identifier).

### 12.2 Add a site (team admin, limit per team)

**Coded (2026-12-11), not installed yet**: option A below. Multi-site
`mcp-site` (one proposal = one site, `site` in the tools, `www/live` for
main and `www/live-<name>` for the others, the check builds the sites
touched, keeps a proposal on its site, refuses a new site outside main);
`mcp-git` sends the `check_path` folders (`sites`) on main (`known`) to
the check; `cp/src/sites.rs`: `wgd site <id> add <name> [--title] |
remove <name> | list` (base template `cp/site-basic` in the binary,
commit on main, `mcp-git sync` + `mcp-site build-live`, Caddy block
`<name>-<id>.<domain>`), limit `[sites] max` (3 by default, main
included, 1 to 20, superadmin page), a host `<name>-<id>` that would be
a team (or the reverse) refused; « Sites » card on the team page
(removal: confirm then type the name). The wildcard DNS
`*.desk.wagu.lu` already exists. Tests: `tests/site-tools.sh` 100/100,
`tests/cp.mjs` 159/159.

What follows is the original design.

§5 says: Hugo folder in the workspace (commit), host
`<site>-<id>.<domain>`, route in the host's Caddy, first build. **What
it does not say, and which is most of the work**: everything else
assumes a single site. `mcp-site` has `sites/main` hard-coded
(`repo.rs`, `SITE`), as do its proposals (`wagu/<id>`), its previews
(`www/preview/<token>`), its publishing (`www/live/current`), `mcp-git`'s
check (`check_path = sites/main`), the tool descriptions and the
persona.

Options:

- **A. Several sites in the workspace** (`sites/<name>/`, what §5 says):
  each `mcp-site` tool takes a `site` (default `main`),
  `www/<name>/live|preview`, one proposal branch per site
  (`wagu/<name>/<id>`), `mcp-git` checks the folder touched, the host's
  Caddy has one block (and one preview block) per site, the persona
  lists the sites. **Recommended**: one repo, one container, the
  existing rights.
- B. One repo and one `mcp-site` per site: stronger isolation, but one
  more container per site on a small server.
- C. A "static" site without the assistant (folder served as is): not
  very useful, the point of wagudesk is that the assistant edits the
  site.

Questions to settle:

1. **The limit**: how many sites per team by default (in addition to
   `main`)? Where to store it (`customer.toml [sites] max`, adjustable in
   « Réglages » by a superadmin)? "Free for now": keep it adjustable for
   a future price.
2. **Names**: `[a-z0-9-]`, and reserved `chat`, `preview`, `auth`,
   `www`, `main`; the host `<site>-<id>.<domain>` must have DNS: is there
   a wildcard record `*.<domain>` (otherwise one record per site, via
   Infomaniak's DNS API)?
3. **Starting content**: a Hugo skeleton (which one? a copy of `main`'s
   theme?) or empty.
4. **Remove a site**: not planned in §5. Folder deleted by a commit and
   host removed? By whom?
5. **Own domain** (`www.client.ch` to a site): later, or at the same
   time? (certificate, proof of domain ownership.)

Order once settled: multi-site `mcp-site` (the big piece, with its
tests), `mcp-git` and the persona, then `wgd site-add` + API + page.

### 12.3 The team's GitHub

Done in the meantime on main (2026-12-10): the wagudesk App, §11. The
design that was here (deploy key first, App later) is no longer
relevant.

### 12.4 Guest access (new)

Request: a person signed in through one of the SSOs (Infomaniak, Google)
gets an organisation linked to their account, with **$0.10 of credit**
on their first organisation.

What exists: any address verified by the provider can already sign in
to wgd-auth (`email_verified` required); it simply sees no team. Team
creation (phase 4) can do everything, the free credit too (wgd-llm's
`/v1/admin/credit`).

Proposed flow: home page with no team → « Essayer wagudesk » (Try
wagudesk) → accepting the terms → `POST /api/guest` → wgd-cp creates the
team (`team create` with the person as admin, `[customer] guest = true`,
identifier taken from the address + random suffix, e.g. `g-ana-7f3k`),
monthly allowance 0, $0.10 given once → the page follows the task, then
opens the chat.

Options on cost, the real issue (one team = a full stack: Postgres,
agent, six MCPs, gateway; and 254 networks at most):

- **A. One stack per guest** (today's code) with caps: N guest teams at
  most on the server, stopping stacks inactive for X days, deletion after
  Y days (depends on §12.1). **Recommended to start**, N small.
- B. A shared "guests" stack, each guest a member: much cheaper, but not
  "their" organisation (no site, members or settings of their own).
- C. On-demand stacks (started at the first sign-in, stopped when idle):
  the right model in the long run, more code (wake-up through the
  gateway).

Proposed risks and safeguards:

- **Credit abuse**: a Google account is created in a minute, so $0.10 ×
  as many accounts. Safeguards: a single guest team per address ("first
  org" = the first ever created, even deleted), global cap (guest teams
  per day, guest budget per month), cheap model imposed, no BYOK… or
  should there be? Per-IP limit on `/api/guest`.
- **Hosting abuse**: a guest site published on
  `<id>.<wagudesk-domain>` can serve phishing under our domain.
  Recommended: no publishing for a guest team (previews only,
  `noindex`), or publishing after approval.
- **Resources**: `mail`, `dns`, `compta` modules off; code workspace (the
  VM runs in the browser: little server cost); one `ws-<id>` repo per
  guest in the GitHub org.
- **Data**: terms and privacy accepted and timestamped; lifetime of an
  inactive guest team (deletion: §12.1).

Questions to settle:

1. The $0.10: once (extra credit) or per month? "First org": other
   organisations afterwards, paid?
2. How many guest teams at most, and what guest budget per month?
3. Publishing the site for a guest: forbidden, or after approval?
4. Lifetime: stop after how many days without a sign-in, delete after
   how many?
5. Guest → customer: is buying a pack enough (packs offered to guests?),
   and who can add members to a guest team?
6. Accepted providers: Infomaniak and Google only (not password)?
   Refused domains (disposable addresses)?
7. Do the terms of use and the privacy page exist?
